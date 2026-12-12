//! The game actions: what trvd answers when a player acts in game, and what it shows the other
//! players of it (docs/research/s7-net-events.md sections 5 to 8, ranked in section 15;
//! docs/research/s7-action-content.md for the game data behind them).
//!
//! The game connection (`crate::world::game`) hands each client event of [`net_event::ACTION_EVENTS`]
//! to [`Actions::on_event`] and sends the player's frames at once, the others' through the world
//! host ([`super::host::WorldHost::relay`]) and the ability inputs through the player's inbox
//! ([`super::inbox`]). Answers due later come from [`Actions::due`] at [`Actions::next_due`].
//!
//! | Client event | To the player | To the others in range |
//! |---|---|---|
//! | `Ping (f64 time, f64 0)` | `Ping (time, world clock)` at once | nothing |
//! | (in game, every `timeouts.world_time_sync`, 60 s) | `ReceiveWorldTimeSynchronization (world clock)` on entity 12 | nothing |
//! | `SetInput (f32, f32 yaw, int keys, f32, f32)` | nothing | `SetRotationLocal (quaternion about y)` when the yaw changed, at most every [`FACING_INTERVAL`]; when the keys changed, an update of the input 0x24 with them and the locomotion state 0x58 they select ([`protocol::input_update`]), reliably |
//! | `BeginJumpWithId (n)` | nothing | `DisableWingsMovement` and `BeginJumpWithId (n)` in one frame |
//! | `EndJumpWithId (n)` | nothing | `EndJumpWithId (n)` |
//! | `MovementUpdate` with velocity y 0 while a jump is not ended ([`Actions::landed`]) | `LandedJumpWithId (n)` | the same |
//! | `EnableWingsMovement` | 0xA2 kind 2 and the 0x84 hide mask; nothing while gliding, as after the wings' `SetClientMounted (2, 13)` | `EnableWingsMovement`, then 0xA2 kind 2 with slot 13 from foot, without a slot from a conveyance, and the mask; the event alone while gliding |
//! | `DisableWingsMovement` | while gliding: 0xA2 back to the conveyance before, and the mask | while gliding: `DisableWingsMovement` and the gliding 0x1EA's `Deactivate`, then the same with the slot; otherwise nothing, since every jump starts with one and the jump's relay carries it |
//! | `SetClientMounted (state, slot)` | 0xA2 kind (-1 for state 0), and the mask with reason 1 set or cleared; slot 13 starts a glide from foot | the same, 0xA2 with the slot, after the gliding 0x1EA's `Deactivate` when it ends a glide |
//! | `HideEquipmentSlot (0, hide, reason)` | the mask | the same |
//! | any event while a held no-ride blocks rides (the world host's `RideBlocked`), or while the player rides a kind its world bars (a PvP match's map rules) | first, the end of the ride or glide the player is on, as above; `SetClientMounted` and `EnableWingsMovement` of a barred kind answered with 0xA2 on foot and the mask; a `SetClientMounted` while a no-ride holds also told to the world host, for a conveyance form's bar and way out (`host::forms`) | the end alone, once |
//! | `BeginOrQueueInteraction (subject, counter, path)` | an ability the engine runs ([`EngineAbilities`]), in full (every class's, a thrown item's, a conveyance's launcher): nothing, the begin goes to the inbox with its mode, a listed class's 0x6C swinging as a class ability's below; a conveyance (an item holding 0xA0): `CooldownComplete (path)` after [`COOLDOWN_AFTER_USE`] (`SetClientMounted` does the mounting); a conveyance's launcher the engine cannot run: `CancelInteractionRPC (counter)`, as for any other subject; `ability_homeworld` in a hub: `TeleportTo (spawn)` after [`HOMEWORLD_CHANNEL`], elsewhere a world change to the hub after it (`crate::travel`); `ability_reviver`: its 0x182's `SetTarget` tombstone's player raised once its channel ran its 0x182's length (`libretrv_world`'s `revive`); a class basic attack: [`Swings`]; another class ability: [`AbilityStrike`]; an item that places an object (`libretrv_world::ObjectCatalog`), a block item (`placeable/block/...`, or one whose cell carries a body: a seed, a fishing pool) and the other `ability_` items (dodge, block removal): nothing, the item and the block tool remembered for the RPCs; a world interactive (an empty path: a chest, a bench): nothing, the client opens its window; a fishing pole (`collections/fishing/`): nothing, the begin goes to the inbox as a cast or a reel (`libretrv_world::fishing`), the world host taking it for the bar's slot-27 pole alone, else `CancelInteractionRPC (counter)` and `CancelFishing`; a key a vault's lock takes (`libretrv_world::locks`): nothing, the world host opens the vault with it or cancels it; a watering can or the Insta-Grower (an item holding 0x3AE or 0x1C6): nothing, the world host waters or grows at the end of its hold, which the client does not end once it is full (OBSERVED for a golden can, the 103-463 water capture); a lockbox (an item with 0x1E2): nothing, the client opens its LOOT BOX window (`libretrv_world::lootbox`); a Club Card (an item with 0x19E): nothing, the client prompts for the club's name and sends `Consume` (`crate::clubs`); a ring box (an item whose 0x31C spawn carries a `ring<Rarity><Stat>` tag, `libretrv_world::lootbox::LootboxBook::ring_box`), a boost, a mysticism potion or an item used by its effects alone (`libretrv_world::boosts`), a bait (`libretrv_world::baits`), an adventure crystal (an item holding 0x336 and 0x62 f23, `libretrv_world::adventures`) or a gearcraft item (`libretrv_world::gearcraft::item_roots`): nothing, the world host uses it up ([`super::EQUIP_ANSWER_DELAY`] later) or cancels it; a coin (an item holding 0x1FC): nothing, the client opens its store page; an unlocker (0x26C): `OnProductLoaded (product)` of the product it gives (`super::content::Catalog::loaded`), cancelled when the catalogue gives none; any other subject: `CancelInteractionRPC (counter)` at once. Every begin but an engine-run one also goes to the inbox as an `Other` | `BeginInteraction (subject)` and the cancel, a conveyance's never dropped (it toggles their copies' mount state, [`protocol::MountState`]); nothing for an engine-run ability, whose begin the engine tells |
//! | `EndOrQueueInteraction (counter, path)` | an engine-run counter's: to the inbox; otherwise it stops the teleport, or the swings, the counter names, a key's or a garden item's goes to the world host, which ends the vault's opening or the hold it began, and a pole's to the inbox | `EndInteraction ()`, but for an engine-run counter |
//! | `BeginOrQueueInteraction` of a picker of a listed class (`AbilityUses::picker`), or of a fuel picker | nothing, the begin goes to the inbox, where the world host turns it into the item the picker plays; a melee pick's swings as the world host answers ([`Answer::picker_begin`]), held for a basic attack's pick, else once ([`picked_held`]), the keys they reach posted beside their strikes ([`Actions::post_strikes`]) | what the engine tells, the picker's id for the item's |
//! | `ReceiveItemRPCFromClient (item, rpc, int, counter, payload)` | `VerifySlot (slot)` on 162 of a picker's counter: to the inbox, where a wrong slot cancels the use; of an engine-run counter or item, `SetProjectileOrigin (origin, direction, ..)` and `SetDirection (direction, target)`: to the inbox, the latter the point of an icicle, `SetPositionTarget (target, position)` on the dash (60) too, a teleport's or a charge's, `SetProjectileOriginAndFire (origin, direction)` on the breath (204) too, a picked use's shot after the item it names (`AbilityInput::Retier`); `SetProjectileOrigin` of another class ability, not on the launcher (273): a shot ([`AbilityStrike`]); `SetAimDirectionAndFire (aim)` on the thrower (57), the charged throw (380) or a fishing net (1020): to the inbox as a throw, of another route's predicted thrower with counter 0, for its draw alone with no drain of its own ([`Actions::throw_rpc`]); every one not engine-run on a drawing component (0xBA 93, 0xBE 95, 0x222 273, 0x2FC 382): to the inbox too, for its draw, with no drain of its own; `SetPlacement`, `DamageBlocks`, `ConfirmBlockDestruction`: a build request for the world host (`crate::world::build`), which answers on the map-data connection (a placed object as a spawn on the world connection); `SetClientCasting (bool)` and `SetAimDirection (vec3f aim)` on the pole (256) of a pole a begin held: to the inbox (`libretrv_world::fishing`); other RPCs: nothing, the name logged once | nothing |
//! | `SetMode (mode)` | the quick-slot component 0x5E with the mode ([`protocol::build_mode_update`]); the mode to the inbox | the same |
//! | `SetFixtureQuickSlotAndMode (slot)` | with no fixture slot held, 0x5E with the slot as the fixture quick slot and the selected one and build mode ([`protocol::fixture_slot_update`]), the mode to the inbox; -1 with one held, both emptied | the mode as `SetMode`'s, when it is set |
//! | `StartEmote (int emote)`, 1 to [`MAX_EMOTE`] | nothing | `StartEmote (emote)` ([`protocol::start_emote`]) |
//! | `StartSpecial (string anim, bool)`, a plain name of at most [`MAX_SPECIAL`] bytes | nothing | `StartClientSpecial (anim, bool)` ([`protocol::start_client_special`]) |
//! | `RequestImmediateRespawn ()` | the world host respawns a dead player whose respawn is allowed ([`super::host::WorldHost::respawn`]): the respawn, which the others see too | the same |
//! | `UserRequestRemoveEffect (i64 effect)` | the world host ends the effect if its player may remove it ([`super::host::WorldHost::click_off`]): the end, which the others see too | the same |
//! | `ResyncRNG (i64 seed)` | nothing: the inbox, which reseeds the player's shot generator | nothing |
//! | `FinishPing`, `FinishTeleport` | nothing; a `FinishTeleport` goes to the world host for a delve's hooks | nothing |
//!
//! The forms, receivers and delays are OBSERVED in S1 and s1b (s7-net-events); answering at once,
//! the echoed ping time, the quaternion of a yaw and the cancel as a refusal are INFERRED. The
//! actor field of a client event is not trusted, and parameters are never logged. A connection
//! has at most [`RELAYS_IN_FLIGHT`] relays and drains waiting on the store thread and drops the
//! rest, counting the relays, as it does movement ([`super::host::TICKS_IN_FLIGHT`]).

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use bytes::Bytes;
use libretrv_codec::RawMessage;
use libretrv_content::tables::{
    AbilityUse, AbilityUses, ItemCatalog, ItemDef, MOUNT_DATA_COMPONENT, Prefabs, RecipeBook,
    StoreItem, UseKind, prefab_key, slot_type,
};
use libretrv_store::WorldKind;
use libretrv_world::abilities::{AbilityInput, Ride as EngineRide, engine_begins};
use libretrv_world::ability_entities::ShotHit;
use libretrv_world::fishing::FishInput;
use libretrv_world::loot_tags::LootTags;
use libretrv_world::lootbox::{LootboxBook, thrown_creatures};
use libretrv_world::{BlockCatalog, ObjectCatalog, SessionId, WorldContent};
use libretrv_world::{baits, boosts, gearcraft};
use tokio::time::Instant;
use tracing::{debug, trace};

use super::Instance;
use super::build::{self, BuildRequest};
use super::classes::CLASS_NUMBERS;
use super::content::Catalog;
use super::host::geode::{self, Route};
use super::host::{Delivery, Strike};
use super::inbox::Inbox;
use super::net_event::{self, Param};
use crate::protocol;
use crate::server::Shared;
use crate::store_actor::WorldHandle;
use crate::telemetry::Outcome;

/// How long after a conveyance's `BeginOrQueueInteraction` its `CooldownComplete` goes out: 0.6 s
/// (OBSERVED 0.46 to 0.65 s after 34 of 34 mount, magrider and wings uses; s7-net-events section
/// 8).
pub(crate) const COOLDOWN_AFTER_USE: Duration = Duration::from_millis(600);

/// The highest movement-key bit set `SetInput` relays: bits 0 to 6 occurred in S1 (OBSERVED,
/// s7-net-events section 5.3); ours.
pub(crate) const MAX_KEYS: i64 = 0x7f;

/// The highest emote number the client names (FACT, its name table `FUN_1405c0c50`: 1 to 10, and
/// 11 for the sleep again).
pub(crate) const MAX_EMOTE: i64 = 11;

/// How long `ability_homeworld` channels before its `TeleportTo`: 2.1 s (OBSERVED 2.115 and
/// 2.128 s; the ability's data says 2.0 s; s7-net-events section 7.3, s7-action-content section
/// 3.2).
pub(crate) const HOMEWORLD_CHANNEL: Duration = Duration::from_millis(2100);

/// Shortest time between two facings relayed for one player: 0.25 s, the official cadence
/// (OBSERVED median, s7-net-events section 5.3).
pub(crate) const FACING_INTERVAL: Duration = Duration::from_millis(250);

/// Most relays of one connection waiting for the store thread; ours, as
/// [`super::host::TICKS_IN_FLIGHT`] for movement.
pub(crate) const RELAYS_IN_FLIGHT: usize = 32;

/// Posts a job, `|store, world| body`, to the world host under the [`RELAYS_IN_FLIGHT`] bound,
/// its slot held until it ran; past the bound the job is dropped and counted. A macro, so that
/// `server.metrics` labels the job by its method.
macro_rules! post_bounded {
    ($self:ident, $host:expr, busy $busy:literal, $what:literal, $($job:tt)+) => {
        post_bounded!(@ $self, $host, trace!($busy), $what, $($job)+)
    };
    ($self:ident, $host:expr, $shared:ident, $what:literal, $($job:tt)+) => {
        post_bounded!(@ $self, $host, $self.drop_relay($shared), $what, $($job)+)
    };
    (@ $self:ident, $host:expr, $full:expr, $what:literal,
        |$store:pat_param, $world:pat_param| $body:expr) => {
        match RelaySlot::take(&$self.in_flight) {
            None => $full,
            Some(slot) => {
                let posted = $host.post_world(move |$store, $world| {
                    let _slot = slot;
                    $body;
                });
                if !posted {
                    trace!(concat!("the world host is gone; ", $what, " dropped"));
                }
            }
        }
    };
}

/// Most answers one connection keeps waiting (cooldowns, teleports); more are not scheduled. Ours:
/// the official client has a use or two in flight.
pub(crate) const MAX_TIMERS: usize = 16;

/// Longest item path trvd repeats in a `CooldownComplete`; a longer one is not taken for a
/// conveyance. Ours: prefab paths are tens of bytes.
pub(crate) const MAX_PATH: usize = 256;

/// Largest `HideEquipmentSlot` reason taken. The reasons are bits of the hide mask (OBSERVED 1 and
/// 8); ours.
pub(crate) const MAX_HIDE_REASON: i64 = 1 << 30;

/// The equipment's slot types, the length of 0x84 field 2 (FACT, the table at `0x141351520`).
const EQUIPMENT_SLOTS: u64 = 53;

/// A held class basic attack swings this long after its begin, then every [`SWING_PERIOD`]
/// (OBSERVED: the first hit 0.19 to 0.36 s after the begin, then a median of 0.407 s;
/// docs/research/s8-combat.md section 3.2). A class ability strikes once, [`FIRST_SWING`] after
/// its begin (ours).
pub(crate) const FIRST_SWING: Duration = Duration::from_millis(300);
pub(crate) const SWING_PERIOD: Duration = Duration::from_millis(400);

/// A swing due this soon after the attack's end still runs (s8-combat section 8.1), and the first
/// swing always does: a click, whose end comes before it, swings once (OBSERVED, s8-combat
/// section 3.2: holds of 0.07 s and more, a hit 0.14 s after the release).
pub(crate) const SWING_GRACE: Duration = Duration::from_millis(150);

/// Longest trvd swings for a held basic attack whose end never comes; ours.
pub(crate) const MAX_HOLD: Duration = Duration::from_secs(30);

/// Most item RPC names one connection logs (each once); ours.
const MAX_RPC_NAMES: usize = 64;

/// A shot counts only within this long of the begin of a class ability's interaction (OBSERVED:
/// projectile spawns 0.09 to 0.16 s after `SetProjectileOrigin`; s8-combat section 8.2 takes a
/// shot only within an open interaction), and at most [`SHOTS_PER_SECOND`] of them; ours.
pub(crate) const SHOT_WINDOW: Duration = Duration::from_secs(15);
pub(crate) const SHOTS_PER_SECOND: u32 = 12;

/// The components whose `SetProjectileOrigin` follows a draw from the client's shot generator, by
/// the index the RPC's int carries (a wire id is twice its index, OBSERVED 116 of 116): the 0xBA's
/// (FACT, docs/research/abilities-icemage.md section 3.7), the 0xBE's, one draw per counter when
/// its charge map holds the key it begins at, 0 (FACT `FUN_1406422e0`, `FUN_140642460`;
/// [`AbilityInput::ChargedShot`]), the 0x222's (FACT `FUN_14065aa60`, `FUN_140659d10`), and the
/// 0x2FC's, once per bullet (FACT `FUN_140697cf0`, [`AbilityInput::FanShot`]), and the 0x7E0's,
/// once per bullet of the row its fuel meets (FACT `FUN_14067e4f0`), as a fan's.
const DRAWING_COMPONENTS: [i64; 5] = [
    93,
    net_event::CHARGED_COMPONENT,
    net_event::LAUNCHER_COMPONENT,
    net_event::FAN_COMPONENT,
    net_event::MULTISHOT_COMPONENT,
];

/// The thrower 0x72's index, which its `SetAimDirectionAndFire (vec3f aim)` carries (FACT
/// `FUN_1407aaa60` sends it, `FUN_1407aa9e0` is the authority's slot 22).
const THROWER_RPC_COMPONENT: i64 = 57;

/// The charged throw 0x2F8's index, which its own `SetAimDirectionAndFire` carries (INFERRED from
/// the wire / 2 rule; one on 57 is taken too). The index is the 0x2F8's alone (FACT, the schema).
const CHARGED_THROW_RPC_COMPONENT: i64 = 380;

/// A fishing net's 0x7F8 index, which its `SetAimDirectionAndFire` carries (FACT the schema's
/// index and the component's one net event; `libretrv_world::nets`).
const NET_RPC_COMPONENT: i64 = 1020;

/// The recall to the hub, the one interaction trvd carries out (OBSERVED path, s7-net-events
/// section 7.1; its form, section 7.3).
const HOMEWORLD_PATH: &[u8] = b"ability_homeworld";
/// The ally revive in bar slot 21 (`libretrv_world`'s `revive`).
const REVIVER_PATH: &[u8] = libretrv_world::REVIVER.as_bytes();
/// How long the revive's channel runs where the prefabs hold no reviver (a placeholder install):
/// the install's (`ability_reviver`'s 0x182 s1 f0; [`Actions::revive_channel`]).
const REVIVE_CHANNEL: Duration = Duration::from_secs(4);
/// An end of the revive's interaction this near its channel's end completes it, as the client
/// ends its own channel when it is full (ours).
const REVIVE_SLACK: Duration = Duration::from_millis(250);

/// The class abilities (`abilities/<class>/...`) and the player's own ability items
/// (`ability_dodge`, `ability_delete_block`, `ability_homeworld`), whose interactions are never
/// cancelled (OBSERVED, s7-net-events section 7.1, s8-combat section 8).
const CLASS_ABILITY_PREFIX: &[u8] = b"abilities/";
const ABILITY_ITEM_PREFIX: &[u8] = b"ability_";

/// Where the fishing poles live, whose begins cast and reel (FACT, the install's
/// `collections/fishing/*_pole`; `libretrv_world::fishing`).
const POLE_PREFIX: &[u8] = b"collections/fishing/";

/// The block items, whose interactions place blocks (OBSERVED, s7-net-events section 7.1;
/// `libretrv_world::BLOCK_ITEM_PREFIX`), and those whose cell carries a body, the seeds and the
/// fishing pools ([`Context::blocks`]).
const BLOCK_ITEM_PREFIX: &[u8] = libretrv_world::BLOCK_ITEM_PREFIX.as_bytes();

/// Most interactions whose held item a connection remembers for their block and object RPCs; ours
/// (a client has one or two open).
pub(crate) const MAX_HELD: usize = 8;

/// The largest quick-slot mode (`KQuickSlotMode` Discovery, 3).
const MAX_QUICK_SLOT_MODE: i64 = 3;

/// The build quick-slot mode (`KQuickSlotMode` Build, 1).
const BUILD_MODE: i64 = 1;

// the abilities libretrv-world's engine runs

/// The classes whose abilities go to libretrv-world's engine, by class file stem: every class a
/// player can be ([`CLASS_NUMBERS`], in its order).
pub(crate) const ENGINE_CLASSES: [&str; CLASS_NUMBERS.len()] = {
    let mut stems = [""; CLASS_NUMBERS.len()];
    let mut i = 0;
    while i < stems.len() {
        stems[i] = CLASS_NUMBERS[i].1;
        i += 1;
    }
    stems
};

/// The abilities whose interactions libretrv-world's engine runs, by [`prefab_key`], with how their
/// shots hit ([`ShotHit::Full`]), the begins libretrv-world takes as its own rather than as an `Other`
/// ([`engine_begins`]).
#[derive(Debug, Clone, Default)]
pub(crate) struct EngineAbilities {
    /// The abilities the engine runs, with how their shots hit.
    runs: BTreeMap<String, ShotHit>,
    /// Every thrower whose client predicts its throw (0x72 f12, a 0x2F8's too), whose
    /// `SetAimDirectionAndFire` draws whatever route its begin took (FACT `FUN_1407a9b70`).
    predicted: BTreeSet<String>,
    /// The conveyances, every item holding 0xA0, whose use `SetClientMounted` serves.
    conveyances: BTreeSet<String>,
    /// Every launcher a conveyance attaches, which never takes a class ability's route.
    launchers: BTreeSet<String>,
    /// The engine-ready pickers of the listed classes, bare ones and fuel pickers too, each with
    /// whether one of the slot types it may play, a slot swap's of its class too, is melee
    /// ([`Actions::picker_begin`]).
    pickers: BTreeMap<String, bool>,
    /// The engine-ready 0x6C items of the listed classes that no picker of their class may play,
    /// which the engine begins and the game connection swings, kept apart from `runs`
    /// ([`Actions::melee_begin`]).
    swings: BTreeSet<String>,
    /// The mounts of the conveyance forms (`libretrv_world::conveyance_forms`), whose ride the
    /// others never see ([`Actions::begin_interaction`]).
    form_mounts: BTreeSet<String>,
}

impl EngineAbilities {
    /// The engine-run abilities of `abilities` for the classes of [`ENGINE_CLASSES`] and the
    /// drinkable flasks, with `prefabs` what they reach and `items` the conveyances.
    pub(crate) fn of(abilities: &AbilityUses, prefabs: &Prefabs, items: &ItemCatalog) -> Self {
        // trvd loops a basic attack's 0x6C, and a basic attack's pick ([`picked_held`]), and pays
        // its f5 at the begin alone, so one of those that spends at each swing start is not run
        // (none on 103-457).
        let spends = |a: &AbilityUse| matches!(&a.kind, UseKind::Melee(melee) if melee.cost > 0);
        let (swings, runs): (Vec<&AbilityUse>, Vec<&AbilityUse>) = ENGINE_CLASSES
            .iter()
            .flat_map(|stem| abilities.class_abilities(stem))
            .filter(|path| abilities.engine_ready(path))
            .filter_map(|path| abilities.get(path).filter(|a| engine_begins(a)))
            .partition(|a| matches!(a.kind, UseKind::Melee(_)));
        let swings = swings
            .into_iter()
            .filter(|a| !(is_basic_attack(a.path.as_bytes()) && spends(a)));
        let mut swings: BTreeSet<String> = swings.map(|a| prefab_key(&a.path)).collect();
        let mut runs: BTreeMap<String, ShotHit> = runs
            .into_iter()
            .map(|a| (prefab_key(&a.path), ShotHit::Full))
            .collect();
        let mut pickers = BTreeMap::new();
        for stem in ENGINE_CLASSES {
            for (picker, plays) in picker_plays(abilities, prefabs, stem) {
                // What a picker may play swings through it alone.
                for played in &plays {
                    swings.remove(&prefab_key(&played.path));
                }
                // A fuel picker always, whose begin has no other route.
                let fuel = matches!(picker.kind, UseKind::FuelPick(_));
                let loops = plays.iter().any(|a| spends(a) && picked_held(picker, a));
                if abilities.engine_ready(&picker.path) && (fuel || !loops) {
                    let melee = plays.iter().any(|a| matches!(a.kind, UseKind::Melee(_)));
                    pickers.insert(picker.path.clone(), melee);
                }
            }
        }
        let mut predicted = BTreeSet::new();
        for ability in abilities.iter() {
            if matches!(&ability.kind, UseKind::Thrower(throw) if throw.predicted) {
                // A bag item never equips (0x82 f0 none, 0 or −1, `Equip::slot_type`); a class's
                // throw, named or picked, equips to its bar's slot and keeps its route. A thrown
                // creature, a piñata, the engine bears or cancels, a Bobble
                // Pod's drawn by its impact too.
                let bag = ability.slot_type.is_none_or(|slot| slot <= 0);
                let creature = !thrown_creatures(abilities, prefabs, &ability.path).is_empty();
                if bag && (abilities.engine_ready(&ability.path) || creature) {
                    runs.entry(ability.path.clone()).or_insert(ShotHit::Full);
                }
                predicted.insert(ability.path.clone());
            }
        }
        // A flask, by its use alone (`libretrv_world::flask`): Q drinks.
        for ability in abilities
            .iter()
            .filter(|a| a.consumes_charges() && engine_begins(a))
        {
            if abilities.drinkable(&ability.path) {
                runs.entry(prefab_key(&ability.path))
                    .or_insert(ShotHit::Full);
            }
        }
        let (mut conveyances, mut launchers) = (BTreeSet::new(), BTreeSet::new());
        for item in &items.items {
            if item.has(MOUNT_DATA_COMPONENT) {
                conveyances.insert(prefab_key(&item.path));
            }
            for path in item.accessories.iter().map(|part| prefab_key(&part.prefab)) {
                if let Some(UseKind::Launcher(_)) = abilities.get(&path).map(|use_| &use_.kind) {
                    if abilities.engine_ready(&path) {
                        runs.entry(path.clone()).or_insert(ShotHit::Full);
                    }
                    launchers.insert(path);
                }
            }
        }
        Self {
            runs,
            predicted,
            conveyances,
            launchers,
            pickers,
            swings,
            form_mounts: BTreeSet::new(),
        }
    }

    /// These abilities with the throws of `forms` (`libretrv_world::conveyance_forms`), each run
    /// on the engine when engine-ready in `abilities`, and their mounts.
    #[must_use]
    pub(crate) fn with_forms(
        mut self,
        forms: &libretrv_world::conveyance_forms::ConveyanceForms,
        abilities: &AbilityUses,
    ) -> Self {
        for path in forms.throws().filter(|path| abilities.engine_ready(path)) {
            self.runs.entry(path.to_owned()).or_insert(ShotHit::Full);
        }
        let mounts = forms.forms.iter().map(|row| prefab_key(&row.mount));
        self.form_mounts.extend(mounts);
        self
    }

    /// These abilities with their modes, for tests.
    #[cfg(test)]
    pub(crate) fn from_paths<'a>(paths: impl IntoIterator<Item = (&'a str, ShotHit)>) -> Self {
        Self {
            runs: paths
                .into_iter()
                .map(|(path, hit)| (prefab_key(path), hit))
                .collect(),
            ..Self::default()
        }
    }

    /// These abilities with the conveyances at `paths`, for tests.
    #[cfg(test)]
    pub(crate) fn with_conveyances<'a>(mut self, paths: impl IntoIterator<Item = &'a str>) -> Self {
        self.conveyances.extend(paths.into_iter().map(prefab_key));
        self
    }

    /// How the ability at `path`, as a begin names it, runs on the engine; `None` when it does
    /// not.
    fn runs(&self, path: &[u8]) -> Option<ShotHit> {
        let path = std::str::from_utf8(path)
            .ok()
            .filter(|path| path.len() <= MAX_PATH)?;
        self.runs.get(&prefab_key(path)).copied()
    }

    /// Whether the picker at `path`, as a begin names it, has a melee variant; `None` for no
    /// picker the engine runs.
    fn picker(&self, path: &[u8]) -> Option<bool> {
        let path = std::str::from_utf8(path).ok()?;
        self.pickers.get(&prefab_key(path)).copied()
    }

    /// Whether the item at `path`, as a begin names it, is a 0x6C the engine begins and the game
    /// connection swings.
    fn swings(&self, path: &[u8]) -> bool {
        names_one_of(&self.swings, path)
    }

    /// Whether the item at `path`, as a begin names it, is a thrower its client predicts.
    fn predicts(&self, path: &[u8]) -> bool {
        names_one_of(&self.predicted, path)
    }

    /// Whether the item at `path`, as a begin names it, is a conveyance.
    fn conveys(&self, path: &[u8]) -> bool {
        names_one_of(&self.conveyances, path)
    }

    /// Whether the item at `path`, as a begin names it, is a launcher a conveyance attaches.
    fn launches(&self, path: &[u8]) -> bool {
        names_one_of(&self.launchers, path)
    }

    /// Whether the item at `path`, as a begin names it, is a conveyance form's mount.
    fn form_mount(&self, path: &[u8]) -> bool {
        names_one_of(&self.form_mounts, path)
    }
}

/// Whether `path`, as a begin names it, is one of `keys` ([`prefab_key`]s).
fn names_one_of(keys: &BTreeSet<String>, path: &[u8]) -> bool {
    std::str::from_utf8(path).is_ok_and(|path| keys.contains(&prefab_key(path)))
}

/// The pickers of the class `stem` with what each may play: a bare one's items of its slot types
/// and of the class's slot swaps onto it, a fuel picker's tiers.
fn picker_plays<'a>(
    abilities: &'a AbilityUses,
    prefabs: &Prefabs,
    stem: &str,
) -> Vec<(&'a AbilityUse, Vec<&'a AbilityUse>)> {
    let own: Vec<&AbilityUse> = abilities
        .class_abilities(stem)
        .filter_map(|path| abilities.get(path))
        .collect();
    let swaps: Vec<(i64, i64)> = own
        .iter()
        .flat_map(|a| prefabs.reach(a.reaches()).prefabs)
        .filter_map(|prefab| prefab.slot_swap())
        .map(|swap| (swap.picker, swap.plays))
        .collect();
    let mut all = Vec::new();
    for &ability in &own {
        let plays: Vec<&AbilityUse> = if let Some(pick) = ability.fuel_pick() {
            let tiers = pick.tiers.iter();
            tiers.filter_map(|(_, tier)| abilities.get(tier)).collect()
        } else if let Some(picker) = abilities.picker(&ability.path) {
            let swapped = swaps
                .iter()
                .filter(|(of, _)| ability.slot_type == Some(*of));
            let slots: Vec<i64> = picker.slots().chain(swapped.map(|(_, at)| *at)).collect();
            let at = |a: &&&AbilityUse| a.slot_type.is_some_and(|slot| slots.contains(&slot));
            own.iter().filter(at).copied().collect()
        } else {
            continue;
        };
        all.push((ability, plays));
    }
    all
}

/// The input of a `SetProjectileOrigin` of `item` on `component`: a fan's or a multishot's on its
/// own component, whose draws its item's data says (the world host, [`AbilityInput::FanShot`]),
/// a charged shooter's on its own ([`AbilityInput::ChargedShot`]), else a shot.
fn shot_input(
    item: Option<i64>,
    component: Option<i64>,
    counter: i64,
    origin: [f32; 3],
    direction: [f32; 3],
) -> AbilityInput {
    match (component, item) {
        (Some(net_event::FAN_COMPONENT | net_event::MULTISHOT_COMPONENT), Some(item)) => {
            AbilityInput::FanShot {
                // The id's eight bytes as they are.
                item: item as u64,
                path: String::new(),
                counter,
                origin,
                direction,
            }
        }
        (Some(net_event::CHARGED_COMPONENT), _) => AbilityInput::ChargedShot {
            counter,
            origin,
            direction,
        },
        _ => AbilityInput::Shot {
            counter,
            origin,
            direction,
        },
    }
}

// the world clock

/// One world's clock in seconds, shared by the game connections of its instance: the world's age
/// since it began (OBSERVED, the new-account capture: every entry told the world's own age, a new
/// adventure world a few seconds, a hub its minutes; `crate::protocol::WorldTime`). Each entry
/// tells it in `WORLD_DATA` f9 and `WORLD_004DBA16`, and the client's `MovementUpdate`, `Confirm`
/// and `Ping` carry it on from there, so a late joiner shares the first one's sky and no client
/// sets it. `ReceiveWorldTimeSynchronization` goes on whole world minutes (OBSERVED, 24 of 24 at
/// k·60 s + 0 to 40 ms; [`WorldClock::next_sync`]).
#[derive(Debug)]
pub(crate) struct WorldClock {
    /// When the world began.
    born: std::time::Instant,
}

impl WorldClock {
    /// The clock of a world that began at `born`.
    pub(crate) fn new(born: std::time::Instant) -> Self {
        Self { born }
    }

    /// The world's seconds now.
    pub(crate) fn now(&self) -> f64 {
        self.at(std::time::Instant::now())
    }

    /// The world's seconds at `at`, as an effect's start or a bullet's spawn carries them.
    pub(crate) fn at(&self, at: std::time::Instant) -> f64 {
        at.saturating_duration_since(self.born).as_secs_f64()
    }

    /// The world's time at `at`, as an entry tells it ([`crate::protocol::world_clock`]).
    pub(crate) fn time_at(&self, at: std::time::Instant) -> crate::protocol::WorldTime {
        crate::protocol::WorldTime { age: self.at(at) }
    }

    /// The first time from `at` on that the clock reads a whole multiple of `period`, when the
    /// world's time synchronization falls due (module docs).
    pub(crate) fn next_sync(&self, at: std::time::Instant, period: Duration) -> std::time::Instant {
        let period = period.as_secs_f64();
        if period <= 0.0 {
            return at;
        }
        let age = self.at(at);
        let due = (age / period).ceil() * period;
        at + Duration::from_secs_f64((due - age).max(0.0))
    }
}

// one connection's actions

/// A conveyance as the server last told it: its kind ([`protocol::ON_FOOT`] for none) and, for the
/// others, its slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Ride {
    kind: i64,
    slot: Option<i64>,
}

impl Ride {
    const ON_FOOT: Self = Self {
        kind: protocol::ON_FOOT,
        slot: None,
    };
}

impl Default for Ride {
    fn default() -> Self {
        Self::ON_FOOT
    }
}

/// What a player rides after a change, for the world host ([`super::host::WorldHost::ride`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Riding {
    /// The slot of the conveyance, through a glide the one ridden before it, the wings' 13
    /// through one from foot that the client mounted (`None` on foot and in a glide from foot it
    /// did not): the one whose launcher it begins.
    pub(crate) slot: Option<i64>,
    /// The conveyance's kind.
    pub(crate) kind: i64,
    /// The slot the others are told: none through a glide from a conveyance.
    pub(crate) shown: Option<i64>,
    /// Whether a change of the bar joins the conveyance's update: when that leaves the hide mask
    /// as it was. Otherwise the two go one after the other ([`ride_frames`]).
    pub(crate) joins: bool,
}

impl Riding {
    /// The ride as the engine hears it: the slot as the others are told it, else the one ridden
    /// before a glide, and the kind, neither on foot, mounted while the client says so.
    pub(crate) fn ride(&self) -> EngineRide {
        EngineRide {
            slot: self.shown.or(self.slot),
            kind: (self.kind != protocol::ON_FOOT).then_some(self.kind),
            mounted: self.slot.is_some(),
        }
    }

    /// The ride as a newcomer's copy of the player is spawned with it
    /// ([`protocol::MountState`]): mounted while the client says so, the slot the others were
    /// told (the conveyance's through a glide off it), the kind.
    pub(crate) fn mount_state(&self) -> protocol::MountState {
        protocol::MountState {
            mounted: self.slot.is_some(),
            slot: self.shown.or(self.slot),
            kind: self.kind,
        }
    }
}

/// An answer due later.
#[derive(Debug)]
enum Due {
    /// The `CooldownComplete` of a conveyance's use.
    Cooldown(Bytes),
    /// The `TeleportTo` at the end of the homeworld channel, unless the interaction `counter`
    /// ends first.
    Teleport { counter: i64, to: [f32; 3] },
    /// Outside a hub, the world change to the hub at the end of the homeworld channel, unless the
    /// interaction `counter` ends first ([`Actions::take_recall`]).
    Recall { counter: i64 },
    /// The end of the revive's channel of the interaction `counter`, unless it ends first or its
    /// 0x182 sends `Cancel` ([`Actions::take_revive`]).
    Revive { counter: i64 },
}

#[derive(Debug)]
struct Timer {
    at: Instant,
    due: Due,
}

/// A frame for the others in range, and how the outboxes take it.
pub(super) type Relay = (Vec<RawMessage>, Delivery);

/// An attack for the world host: the strike, and the class ability whose interaction made it, by
/// prefab path, which says what it does to blocks
/// ([`super::host::WorldHost::attack_blocks`]).
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Attack {
    /// The strike.
    pub(super) strike: Strike,
    /// The ability's prefab path, as `BeginOrQueueInteraction` named it.
    pub(super) ability: Option<Bytes>,
    /// The interaction counter it falls in, when known.
    pub(super) counter: Option<i64>,
    /// Which swing's hit it is, for a swing timed by its animations.
    pub(super) timed: Option<SwingHit>,
}

/// What one client event gets.
#[derive(Debug, Default)]
pub(super) struct Answer {
    /// Frames for the player, in order.
    pub(super) own: Vec<Vec<RawMessage>>,
    /// Frames for the other players in range, in order.
    pub(super) others: Vec<Relay>,
    /// Attacks for the world host to resolve.
    pub(super) strikes: Vec<Attack>,
    /// Block edits for the world host to carry out.
    pub(super) builds: Vec<BuildRequest>,
    /// A new facing (yaw, radians) for the world host to keep.
    pub(super) facing: Option<f32>,
    /// The player asks to respawn, for the world host.
    pub(super) respawn: bool,
    /// The player asks to end its effects of these ids, for the world host.
    pub(super) click_off: Vec<i64>,
    /// The weapon slot's hide mask after a change, for the world host to take the weapon off the
    /// model or put it back.
    pub(super) weapon_hidden: Option<i64>,
    /// What the player rides after a change, for the world host ([`Actions::carry_out`]); the
    /// conveyance's updates ([`Actions::ride_on`]) are then the last of `own` and `others`.
    pub(super) riding: Option<Riding>,
    /// An interaction with a world entity or a key (its subject and counter), for the world host
    /// to let stand when the entity is a chest or a vault takes the key, and to cancel otherwise
    /// ([`super::host::WorldHost::world_interaction`]).
    pub(super) interactive: Option<(i64, i64)>,
    /// The end of a key's use or a garden item's hold (its counter), for the world host to end
    /// the vault's opening or the hold it began ([`super::host::WorldHost::end_key`]).
    pub(super) key_end: Option<i64>,
    /// A consumable's use (its item and counter), for the world host to carry out or cancel
    /// ([`super::host::WorldHost::use_box`]).
    pub(super) used: Option<(i64, i64)>,
    /// A held basic attack began (its counter and ability): the game connection asks the world
    /// host how its swings fall ([`Actions::set_plan`]).
    pub(super) swing_begin: Option<(i64, Bytes)>,
    /// A picker with a melee variant began (its counter, its item and its path): the game
    /// connection asks the world host whether it swings ([`Actions::swing_picked`]).
    pub(super) picker_begin: Option<(i64, i64, Bytes)>,
    /// Ability inputs for the player's inbox, in order ([`Actions::post_inputs`]).
    pub(super) inputs: Vec<AbilityInput>,
    /// Shots and throws for the inbox that only draw, put before `inputs` with no drain of their
    /// own: the next drain or the tick takes them.
    pub(super) draws: Vec<AbilityInput>,
    /// Whether the player's client mounted (true) or got off (false) while a no-ride held it on
    /// foot, for the world host's conveyance form, whose way out a mount is
    /// ([`super::host::WorldHost::ride_while_blocked`]).
    pub(super) ride_blocked: Option<bool>,
    /// `FinishTeleport`: the client stands where its teleport put it, for the world host's delve
    /// hooks ([`super::host::WorldHost::delve_teleport_finished`]).
    pub(super) teleported: bool,
    /// A cave's calls for the world host ([`super::host::WorldHost::geode_ask`]), in order.
    pub(super) geode: Vec<geode::Ask>,
}

impl Answer {
    fn for_player(message: RawMessage) -> Self {
        Self {
            own: vec![vec![message]],
            ..Self::default()
        }
    }

    fn for_others(frame: Vec<RawMessage>, delivery: Delivery) -> Self {
        Self {
            others: vec![(frame, delivery)],
            ..Self::default()
        }
    }

    fn extend(&mut self, other: Self) {
        self.own.extend(other.own);
        self.others.extend(other.others);
        self.strikes.extend(other.strikes);
        self.builds.extend(other.builds);
        self.facing = other.facing.or(self.facing);
        self.respawn |= other.respawn;
        self.click_off.extend(other.click_off);
        self.weapon_hidden = other.weapon_hidden.or(self.weapon_hidden);
        self.riding = other.riding.or(self.riding);
        self.interactive = other.interactive.or(self.interactive);
        self.key_end = other.key_end.or(self.key_end);
        self.used = other.used.or(self.used);
        self.swing_begin = other.swing_begin.or(self.swing_begin.take());
        self.picker_begin = other.picker_begin.or(self.picker_begin.take());
        self.inputs.extend(other.inputs);
        self.draws.extend(other.draws);
        self.ride_blocked = other.ride_blocked.or(self.ride_blocked);
        self.teleported |= other.teleported;
        self.geode.extend(other.geode);
    }

    fn for_inbox(input: AbilityInput) -> Self {
        Self {
            inputs: vec![input],
            ..Self::default()
        }
    }
}

/// What the handlers know of the player and its world.
pub(super) struct Context<'a> {
    /// The player's entity id.
    pub(super) entity: u64,
    /// Its world's clock.
    pub(super) clock: &'a WorldClock,
    /// Where `ability_homeworld` sends the player: the hub's spawn, `None` outside a hub (a recall
    /// from another world is a world change to the hub, [`Actions::take_recall`]).
    pub(super) home: Option<[f32; 3]>,
    /// When the event is handled.
    pub(super) now: Instant,
    /// The held items that place objects (`libretrv_world::WorldContent::objects`).
    pub(super) objects: &'a ObjectCatalog,
    /// The blocks and the held items that place them (`libretrv_world::WorldContent::blocks`).
    pub(super) blocks: &'a BlockCatalog,
    /// The items a vault's lock takes (`libretrv_world::WorldContent::vault_keys`).
    pub(super) keys: &'a [String],
    /// The item catalog, which names the lockboxes.
    pub(super) items: &'a ItemCatalog,
    /// The prefabs and the lootbox rules, which name the ring boxes.
    pub(super) prefabs: &'a Prefabs,
    pub(super) lootboxes: &'a LootboxBook,
    /// The recipes, which name the crafted gearcraft items (`libretrv_world::gearcraft::item_roots`).
    pub(super) recipes: &'a RecipeBook,
    /// The loot tables, which name the boosts whose loot modifiers trvd serves.
    pub(super) loot_tags: &'a LootTags,
    /// The abilities the engine runs.
    pub(super) engine: &'a EngineAbilities,
    /// The event's field 4, the component that handles it: an item RPC's container (s7-net-events
    /// section 3.2).
    pub(super) component: Option<u32>,
    /// The store's catalogue, which names an unlocker's product.
    pub(super) catalog: Option<&'a Catalog>,
    /// The kind of its world: a cave's routes go to their owners (`host::geode`).
    pub(super) kind: WorldKind,
}

impl<'a> Context<'a> {
    pub(super) fn new(
        instance: &'a Instance,
        content: &'a WorldContent,
        engine: &'a EngineAbilities,
        entity: u64,
        now: Instant,
    ) -> Self {
        // The spawn block's centre at its floor, where libretrv-world puts players: (63.5, 85, 64.5)
        // in the hub, against the official (63.5, 85.1, 64.5).
        let home = (instance.world.kind == WorldKind::Hub).then(|| {
            let [x, y, z] = instance.spawn().map(f64::from);
            [(x + 0.5) as f32, y as f32, (z + 0.5) as f32]
        });
        Self {
            entity,
            clock: &instance.clock,
            home,
            now,
            objects: &content.objects,
            blocks: &content.blocks,
            keys: &content.vault_keys,
            items: &content.items,
            prefabs: &content.prefabs,
            lootboxes: &content.lootboxes,
            recipes: &content.recipes,
            loot_tags: &content.loot_tags,
            engine,
            component: None,
            catalog: None,
            kind: instance.world.kind,
        }
    }
}

/// When a held basic attack's hits fall when its ability's swings are read from the install
/// ([`super::host::WorldHost::swing_plan`]): the client plays one swing after another at its
/// attack speed, each the next variant of the ability's cycle, the next one beginning at the
/// last one's `interruptible` event, and its melee component hits at each hit window and single
/// hit (FACT, the swing animations and their set, docs/research/w13c-granny-swings.md section 4;
/// the timing OBSERVED on rig 2). Times are in seconds of the animations at speed 1.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SwingPlan {
    /// The variant the first swing plays.
    pub(crate) start: usize,
    /// Its variants.
    pub(crate) variants: Vec<PlannedSwing>,
}

/// The world host's answer to the begin of a picker that plays a melee item
/// ([`super::host::WorldHost::picked_swings`]).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PickedSwings {
    /// The item's prefab path, which the strikes hit as.
    pub(crate) path: Bytes,
    /// Whether it swings while held ([`picked_held`]), else once.
    pub(crate) held: bool,
    /// How its swings fall.
    pub(crate) plan: Option<SwingPlan>,
}

/// One variant of a [`SwingPlan`].
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlannedSwing {
    /// Its hits' times.
    pub(crate) hits: Vec<f32>,
    /// The text keys it plays that a 0x278 of the content names, in time order: seconds, key.
    pub(crate) keys: Vec<(f32, String)>,
    /// When the next swing begins.
    pub(crate) next_at: f32,
    /// The next swing's variant.
    pub(crate) after: usize,
    /// How fast the client plays it: the attack speed stat × 0.01 for a variant the set scales
    /// (FACT, the "Attack Speed" parameter, `FUN_140777aa0` at `0x140778605`, through the
    /// variant's `Time shift`), else 1 (`libretrv_content::granny::gsf::scaled_variants`).
    pub(crate) rate: f32,
}

impl PlannedSwing {
    /// When the next of its hits and keys falls, from the hit `hit` and the key `key`.
    fn next_event(&self, hit: usize, key: usize) -> Option<f32> {
        let hit = self.hits.get(hit).copied();
        let key = self.keys.get(key).map(|(at, _)| *at);
        match (hit, key) {
            (Some(hit), Some(key)) => Some(hit.min(key)),
            (hit, key) => hit.or(key),
        }
    }
}

/// Which hit of which swing of a [`SwingPlan`] a strike is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SwingHit {
    /// The swing's variant.
    pub(crate) variant: usize,
    /// The hit, by index in the variant's hits.
    pub(crate) hit: usize,
    /// When the swing began.
    pub(crate) began: std::time::Instant,
    /// The plan's rate.
    pub(crate) rate: f32,
}

/// How a held basic attack's swings are timed.
#[derive(Debug, Clone)]
enum Timing {
    /// The world host has not answered yet ([`SwingPlan`]): nothing before the first swing.
    Waiting,
    /// Every [`SWING_PERIOD`] from [`FIRST_SWING`] (an ability without read swings).
    Fixed,
    /// By the swing animations: the swing of `variant` begun at `start`, its hits up to `hit`
    /// struck and its keys up to `key` fired.
    Animated {
        plan: Arc<SwingPlan>,
        variant: usize,
        start: Instant,
        hit: usize,
        key: usize,
    },
}

/// A held basic attack's swings. The official server works out every hit itself: no client
/// message names the mob (docs/research/s8-combat.md section 3). A class basic attack held down
/// swings as the client animates it when its ability's swings were read from the install
/// ([`SwingPlan`], the world host's answer to the begin): one swing after another at the player's
/// attack speed, each the next variant, a strike at each of its hit windows and single hits, and no
/// new swing after the end (FACT, the animations and their set; OBSERVED on rig 2,
/// docs/research/w13c-granny-swings.md section 4.1). Any other basic attack swings [`FIRST_SWING`]
/// after its begin and then every [`SWING_PERIOD`] until its end (OBSERVED cadence); a click,
/// whose end comes before its first swing, swings once ([`SWING_GRACE`]). Each swing, class ability
/// and shot goes to the world host as a [`Strike`] ([`super::host::WorldHost::strike`]), which
/// finds the mobs it hits from the player's position and the facing of its last `SetInput`.
#[derive(Debug, Clone)]
struct Swings {
    /// The interaction's counter, which its end names.
    counter: i64,
    /// How its swings are timed.
    timing: Timing,
    /// When it began: the first swing's start.
    began: Instant,
    /// When it ended, if it did: an animated swing begins only before (the client begins its
    /// next swing at the last one's `interruptible` only while the button is held; OBSERVED, rig
    /// 2: no swing after a release).
    ended: Option<Instant>,
    /// When the next fixed swing is due.
    next: Instant,
    /// When the first swing is due, which runs however soon the attack ends: a click swings once.
    first: Instant,
    /// The last moment a swing may run: [`MAX_HOLD`] after the begin, or [`SWING_GRACE`] after
    /// the end, never before the first swing. An animated swing begun by then strikes all its
    /// hits, as the client plays it out.
    until: Instant,
}

impl Timing {
    /// The timing of `plan` for an attack begun at `began`; the fixed one without a plan.
    fn of(plan: Option<SwingPlan>, began: Instant) -> Self {
        match plan {
            Some(plan)
                if !plan.variants.is_empty() && plan.variants.iter().all(|v| v.rate > 0.0) =>
            {
                Self::Animated {
                    variant: plan.start.min(plan.variants.len() - 1),
                    plan: Arc::new(plan),
                    start: began,
                    hit: 0,
                    key: 0,
                }
            }
            _ => Self::Fixed,
        }
    }
}

/// A class ability's strikes: one [`FIRST_SWING`] after its begin, or, with a
/// [`SwingPlan`] from the world host, one at each hit window and single hit of its swing's
/// animation at the player's attack speed (the knight's smash at 0.8 s of its slam, the candy
/// barbarian's whirlwind at the end of its window), whatever the button does: the client plays
/// the ability's animation out. A timed one is kept to its swing's next-swing point, where its
/// melee slow comes off ([`Actions::slow_until`]).
#[derive(Debug, Clone)]
struct AbilityStrike {
    /// Its interaction's counter.
    counter: i64,
    /// When it began.
    began: Instant,
    /// How its strikes are timed.
    timing: Timing,
}

impl AbilityStrike {
    /// When its next strike is due.
    fn next(&self) -> Instant {
        match &self.timing {
            Timing::Waiting | Timing::Fixed => self.began + FIRST_SWING,
            Timing::Animated {
                plan,
                variant,
                start,
                hit,
                ..
            } => plan.variants.get(*variant).map_or(*start, |swing| {
                let at = swing.hits.get(*hit).copied();
                *start + animation_time(at.unwrap_or(swing.next_at.max(MIN_SWING)), swing.rate)
            }),
        }
    }

    /// Its strikes due by `now` (`None` for an untimed one), and whether to keep it: more are to
    /// come, or a timed one's next-swing point is ahead.
    fn due(&mut self, now: Instant) -> (Vec<Option<SwingHit>>, bool) {
        if matches!(self.timing, Timing::Waiting) && now >= self.began + FIRST_SWING {
            // No answer by then: the fixed strike.
            self.timing = Timing::Fixed;
        }
        match &mut self.timing {
            Timing::Waiting => (Vec::new(), true),
            Timing::Fixed => {
                if now >= self.began + FIRST_SWING {
                    (vec![None], false)
                } else {
                    (Vec::new(), true)
                }
            }
            Timing::Animated {
                plan,
                variant,
                start,
                hit,
                ..
            } => {
                let Some(swing) = plan.variants.get(*variant) else {
                    return (Vec::new(), false);
                };
                let hits = &swing.hits;
                let mut due = Vec::new();
                while let Some(&at) = hits.get(*hit) {
                    if *start + animation_time(at, swing.rate) > now {
                        break;
                    }
                    due.push(Some(SwingHit {
                        variant: *variant,
                        hit: *hit,
                        began: start.into_std(),
                        rate: swing.rate,
                    }));
                    *hit += 1;
                }
                let point = *start + animation_time(swing.next_at.max(MIN_SWING), swing.rate);
                (due, *hit < hits.len() || point > now)
            }
        }
    }
}

impl Swings {
    /// The swings of the interaction `counter` begun at `now`, waiting for the world host.
    fn waiting(counter: i64, now: Instant) -> Self {
        Self {
            counter,
            timing: Timing::Waiting,
            began: now,
            ended: None,
            next: now + FIRST_SWING,
            first: now + FIRST_SWING,
            until: now + MAX_HOLD,
        }
    }

    /// When its next strike or swing is due.
    fn due(&self) -> Instant {
        match &self.timing {
            Timing::Waiting => self.first,
            Timing::Fixed => self.next,
            Timing::Animated {
                plan,
                variant,
                start,
                hit,
                key,
            } => plan.variants.get(*variant).map_or(*start, |swing| {
                let at = swing.next_event(*hit, *key);
                *start + animation_time(at.unwrap_or(swing.next_at.max(MIN_SWING)), swing.rate)
            }),
        }
    }
}

/// `at` seconds of an animation at speed 1 played at `rate`, to the microsecond.
fn animation_time(at: f32, rate: f32) -> Duration {
    let micros = (f64::from(at) / f64::from(rate) * 1e6).round();
    Duration::from_micros(if micros.is_finite() {
        micros.clamp(0.0, 3.6e9) as u64
    } else {
        0
    })
}

/// The most hits one call of [`Actions::attacks`] gives (ours: a guard).
const MAX_HITS_AT_ONCE: usize = 64;

/// The shortest time between two animated swings, in seconds at speed 1 (ours: a guard).
const MIN_SWING: f32 = 0.05;

/// The longest animation name a `StartSpecial` relays, in bytes (ours: a guard).
const MAX_SPECIAL: usize = 64;

/// How long the client event `name` excuses the moves after it from the movement checks: a
/// teleport's end or a respawn, or an interaction, which may move the player itself (`host`'s
/// `motion`).
fn excuse_of(name: &str) -> Option<std::time::Duration> {
    match name {
        net_event::FINISH_TELEPORT | net_event::REQUEST_IMMEDIATE_RESPAWN => {
            Some(super::host::EXCUSE_TELEPORT)
        }
        net_event::BEGIN_OR_QUEUE_INTERACTION | net_event::END_OR_QUEUE_INTERACTION => {
            Some(super::host::EXCUSE_INTERACTION)
        }
        _ => None,
    }
}

/// A glide's end as the others see it: `DisableWingsMovement` and the gliding 0x1EA's `Deactivate`
/// in one frame (OBSERVED in about 25 of 58 glide ends, those a jump ended).
fn glide_end(entity: u64) -> Vec<RawMessage> {
    vec![
        protocol::wings_movement(entity, false),
        protocol::glide_off(entity),
    ]
}

/// The game actions of one world connection (module docs).
#[derive(Debug, Default)]
pub(super) struct Actions {
    /// How the last item RPC was met where it was not served or dropped, for the telemetry
    /// ([`Actions::take_rpc_outcome`]).
    rpc_outcome: Option<Outcome>,
    /// Whether the player's last movement update had it in the air, for a cave's landing
    /// ([`Actions::landed`]).
    airborne: bool,
    /// The caps and desyncs met since the telemetry last took them ([`Actions::take_noted`]):
    /// class, key, count.
    noted: Vec<(&'static str, &'static str, u64)>,
    /// A recall's channel ended outside a hub ([`Actions::take_recall`]).
    recall: bool,
    /// The revive under way: its interaction's counter, and its 0x182's `SetTarget` once sent.
    reviving: Option<(i64, Option<i64>)>,
    /// The tombstone a full revive channel was held on ([`Actions::take_revive`]).
    revive: Option<i64>,
    /// Where the hub's recall last sent the player by `TeleportTo` ([`Actions::take_teleported`]).
    teleported: Option<[f32; 3]>,
    /// The player's facing from its last `SetInput`.
    yaw: Option<f32>,
    /// The swings of the basic attack held down.
    swings: Option<Swings>,
    /// The text keys its swings reached, for the world host ([`Actions::post_strikes`]).
    text_keys: Vec<String>,
    /// Class abilities' strikes, due later ([`AbilityStrike`]).
    ability_strikes: Vec<AbilityStrike>,
    /// The last class ability's interaction: its counter and when it began, until it ends.
    open_ability: Option<(i64, Instant)>,
    /// The prefab paths of the last [`MAX_HELD`] class abilities' interactions, by counter,
    /// oldest first: what their strikes do to blocks.
    ability_paths: VecDeque<(i64, Bytes)>,
    /// Shots taken in the current second, and when that second began.
    shots: (u32, Option<Instant>),
    /// Item RPC names logged.
    rpc_names: HashSet<String>,
    /// The conveyance the player rides, as last told.
    ride: Ride,
    /// What it rode before it started gliding, while it glides.
    before_glide: Option<Ride>,
    /// Its jump begun and not ended (`BeginJumpWithId` with no `EndJumpWithId` yet), which a
    /// landing ends ([`Actions::landed`]).
    open_jump: Option<i64>,
    /// Until when its moves are excused from the movement checks: a while after its client's
    /// `FinishTeleport`, a respawn or an interaction ([`Actions::excuses`]).
    excused_until: Option<Instant>,
    /// Whether its client says it is mounted (0xA2 f0): from its `SetClientMounted` of a
    /// conveyance until it is on foot.
    mounted: bool,
    /// The `HideEquipmentSlot` reasons in force for the weapon's slot, ORed: the equipment
    /// component's hide mask.
    hide_mask: i64,
    /// The same for the other equipment slots the client hides (the banner's, the hat's, the
    /// face's), by slot type.
    slot_masks: BTreeMap<u64, i64>,
    /// Answers due later, at most [`MAX_TIMERS`].
    timers: Vec<Timer>,
    /// When the next time synchronization is due, and the interval, once in game.
    sync: Option<(Instant, Duration)>,
    /// The yaw last relayed, and when.
    facing: Option<(f32, Instant)>,
    /// The yaw last handed to the world host to keep (`f32` bits).
    kept_yaw: Option<u32>,
    /// The movement keys of the last `SetInput` relayed.
    keys: Option<i64>,
    /// Relays waiting for the store thread.
    in_flight: Arc<AtomicUsize>,
    /// Relays dropped because [`RELAYS_IN_FLIGHT`] were waiting.
    dropped_relays: u64,
    /// What the last [`MAX_HELD`] block, block-tool and engine-run interactions hold, by counter,
    /// oldest first.
    held: VecDeque<(i64, Held)>,
    /// The quick-slot mode from the last `SetMode` (0 adventure, 1 build).
    mode: i64,
    /// The inventory slot `SetFixtureQuickSlotAndMode` made the fixture quick slot; `None` for
    /// none (the exe's -1).
    fixture_slot: Option<i64>,
    /// The items of the last [`MAX_HELD`] begins of a thrower its client predicts, oldest first.
    throws: VecDeque<i64>,
    /// The inbox the world host marks while a held no-ride blocks the player's rides, and with
    /// the kinds its world bars ([`Inbox::barred_rides`]).
    rides: Option<Inbox>,
    /// Whether the last conveyance begun is a conveyance form's mount, until its
    /// `SetClientMounted`: a ride the others are not told ([`Actions::set_client_mounted`]).
    form_ride: bool,
}

/// What an interaction holds, for its block RPCs (`crate::world::build`) and the inbox.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Held {
    /// A block item, by its prefab path.
    Block(Bytes),
    /// An item that places an object, by its prefab path.
    Object(Bytes),
    /// A framework item, by its prefab path, and the name of the blueprint it builds
    /// (`crate::world::build`'s frameworks).
    Framework { item: Bytes, name: String },
    /// `ability_delete_block`, or a class ability (mining).
    BlockTool,
    /// An ability the engine runs, begun with the item `item`: its block RPCs are the block
    /// tool's, its end, shots and aims go to the inbox.
    Engine {
        /// The item's entity id, as the begin named it.
        item: i64,
    },
    /// A picker's use, as [`Held::Engine`], whose RPCs name the item it plays: the world host
    /// checks them against the pick.
    Picked,
    /// A key's use, which a vault near may take, or a watering can's or the Insta-Grower's hold:
    /// its end is the world host's.
    Key,
    /// A fishing pole's cast or reel (`libretrv_world::fishing`): its end and the pole's item RPCs go
    /// to the inbox.
    Pole {
        /// The pole's entity id, as the begin named it.
        item: i64,
    },
}

impl Actions {
    /// The player entered its world: time synchronizations follow at `first`, then every
    /// `period` ([`WorldClock::next_sync`]).
    pub(super) fn entered(&mut self, first: Instant, period: Duration) {
        self.sync = Some((first, period));
    }

    /// Keeps the player's rides to what the world host marks in its `inbox`.
    pub(super) fn follow_rides(&mut self, inbox: Option<Inbox>) {
        self.rides = inbox;
    }

    /// Answers a client event of [`net_event::ACTION_EVENTS`] (module docs); `None` when its
    /// parameters are not in the event's layout, and it is then ignored.
    pub(super) fn on_event(
        &mut self,
        context: &Context<'_>,
        name: &str,
        params: &[Param],
    ) -> Option<Answer> {
        let (hidden, ridden) = (self.hide_mask, self.riding());
        // While a no-ride holds, or a barred kind is ridden, the ride ends at the player's next
        // event, told once, even when that event is ignored.
        let barred = self.rides.as_ref().map_or(0, Inbox::barred_rides);
        let unseated = (self.ride_barred(barred))
            .then(|| self.unseat(context.entity))
            .flatten();
        let answer = match (unseated, self.answer_event(context, name, params, barred)) {
            (Some(mut unseated), Some(answer)) => {
                unseated.extend(answer);
                Some(unseated)
            }
            (unseated, answer) => answer.or(unseated),
        };
        // A changed hide mask takes the weapon off the model or puts it back: the world host's
        // (`super::host::WorldHost::hide_weapon`); it also keeps what the player rides.
        answer.map(|mut answer| {
            if self.hide_mask != hidden {
                answer.weapon_hidden = Some(self.hide_mask);
            }
            if self.riding() != ridden {
                let joins = self.hide_mask == hidden;
                answer.riding = Some(Riding {
                    joins,
                    ..self.riding()
                });
            }
            answer
        })
    }

    /// The event's own answer for [`Actions::on_event`], the conveyance kinds `barred` a bit
    /// each, all four while a no-ride holds.
    fn answer_event(
        &mut self,
        context: &Context<'_>,
        name: &str,
        params: &[Param],
        barred: u8,
    ) -> Option<Answer> {
        let entity = context.entity;
        let blocked = barred == libretrv_world::minigame::ALL_RIDES;
        if let Some(hold) = excuse_of(name) {
            let until = context.now + hold;
            self.excused_until = Some(self.excused_until.map_or(until, |at| at.max(until)));
        }
        match name {
            net_event::PING => {
                let [Param::F64(time), ..] = params else {
                    return None;
                };
                Some(Answer::for_player(protocol::ping_answer(
                    entity,
                    *time,
                    context.clock.now(),
                )))
            }
            net_event::SET_INPUT => self.set_input(context, params),
            net_event::BEGIN_JUMP_WITH_ID => {
                // Relayed, and heard by the world's jump triggers; in a cave, a thrust's too.
                let jump = params.first()?.as_i64()?;
                self.open_jump = Some(jump);
                let mut answer = Answer {
                    inputs: vec![AbilityInput::Jumped],
                    ..Answer::for_others(protocol::jump_begin_relay(entity, jump), Delivery::Lossy)
                };
                answer.extend(geode_jump(context, name, params).unwrap_or_default());
                Some(answer)
            }
            net_event::END_JUMP_WITH_ID => {
                let jump = params.first()?.as_i64()?;
                if self.open_jump == Some(jump) {
                    self.open_jump = None;
                }
                let mut answer = Answer::for_others(
                    vec![protocol::jump_end_relay(entity, jump)],
                    Delivery::Lossy,
                );
                answer.extend(geode_jump(context, name, params).unwrap_or_default());
                Some(answer)
            }
            net_event::ENABLE_WINGS_MOVEMENT if blocked => Some(self.stay_on_foot(entity)),
            // A conveyance form takes its client off and lets it out by these (`host::forms`).
            net_event::SET_CLIENT_MOUNTED if blocked => {
                let mut answer = self.stay_on_foot(entity);
                answer.ride_blocked = mounted(params);
                Some(answer)
            }
            net_event::ENABLE_WINGS_MOVEMENT if bars(barred, protocol::WINGS_KIND) => {
                Some(self.stay_on_foot(entity))
            }
            net_event::SET_CLIENT_MOUNTED if mounts_barred(params, barred) => {
                Some(self.stay_on_foot(entity))
            }
            net_event::ENABLE_WINGS_MOVEMENT => Some(self.enable_wings(entity)),
            net_event::DISABLE_WINGS_MOVEMENT => Some(self.disable_wings(entity)),
            net_event::SET_CLIENT_MOUNTED => self.set_client_mounted(entity, params),
            net_event::HIDE_EQUIPMENT_SLOT => self.hide_equipment_slot(entity, params, blocked),
            net_event::BEGIN_OR_QUEUE_INTERACTION => match geode::tools::begin(context, params) {
                Route::Handled(answer) => Some(answer),
                Route::NotHandled => self.begin_interaction(context, params),
            },
            net_event::END_OR_QUEUE_INTERACTION => match geode::tools::end(context, params) {
                Route::Handled(answer) => Some(answer),
                Route::NotHandled => self.end_interaction(context, params),
            },
            net_event::RECEIVE_ITEM_RPC_FROM_CLIENT => Some(self.item_rpc(context, params)),
            net_event::SET_MODE => match geode_set_mode(context, params) {
                Route::Handled(answer) => Some(answer),
                Route::NotHandled => self.set_mode(entity, params),
            },
            net_event::SET_FIXTURE_QUICK_SLOT_AND_MODE => self.set_fixture_slot(entity, params),
            net_event::START_SPECIAL => {
                // The others play the animation the client names (an epic pose's, one): a short
                // path of plain characters, or nothing (ours).
                let [Param::Text(anim), on, ..] = params else {
                    return None;
                };
                let (anim, on) = (anim.expose(), on.as_i64()? != 0);
                let plain = |b: &u8| b.is_ascii_alphanumeric() || b"_-/.".contains(b);
                ((1..=MAX_SPECIAL).contains(&anim.len()) && anim.iter().all(plain)).then(|| {
                    let special = protocol::start_client_special(entity, anim, on);
                    Answer::for_others(vec![special], Delivery::Lossy)
                })
            }
            net_event::START_EMOTE => {
                // The emotes the client names (FACT, protocol::EMOTES; 11 is the sleep again).
                let emote = params.first()?.as_i64()?;
                (1..=MAX_EMOTE).contains(&emote).then(|| {
                    Answer::for_others(vec![protocol::start_emote(entity, emote)], Delivery::Lossy)
                })
            }
            net_event::REQUEST_IMMEDIATE_RESPAWN => Some(Answer {
                respawn: true,
                ..Answer::default()
            }),
            net_event::USER_REQUEST_REMOVE_EFFECT => Some(Answer {
                click_off: vec![params.first()?.as_i64()?],
                ..Answer::default()
            }),
            net_event::RESYNC_RNG => {
                // The seed's eight bytes as they are.
                let seed = params.first()?.as_i64()? as u64;
                Some(Answer::for_inbox(AbilityInput::Resync { seed }))
            }
            // FinishTeleport closes the server's TeleportTo: no answer; a delve's hooks take it.
            net_event::FINISH_TELEPORT => Some(Answer {
                teleported: true,
                ..Answer::default()
            }),
            // FinishPing closes the server's Ping: no answer.
            _ => Some(Answer::default()),
        }
    }

    /// What the player rides, for the world host.
    fn riding(&self) -> Riding {
        Riding {
            slot: (self.before_glide.and_then(|before| before.slot))
                .or(self.ride.slot)
                .filter(|_| self.mounted),
            kind: self.ride.kind,
            shown: self.ride.slot,
            joins: true,
        }
    }

    /// `SetInput`: its yaw, when it changed and [`FACING_INTERVAL`] has passed since the last one
    /// relayed, goes to the others as `SetRotationLocal`, and whenever it changed to the world
    /// host to keep for the player's transform, as the client sets its transform on every
    /// `SetInput` (FACT `FUN_140774210`). The client sends `SetInput` every 0.25 s changed or not,
    /// so a yaw held back from the others goes with the next one.
    fn set_input(&mut self, context: &Context<'_>, params: &[Param]) -> Option<Answer> {
        let [_, Param::F32(yaw), keys, ..] = params else {
            return None;
        };
        let yaw = *yaw;
        if !yaw.is_finite() {
            return None;
        }
        self.yaw = Some(yaw);
        let mut answer = Answer::default();
        // New movement keys go to the others with the locomotion state they select, reliably:
        // their clients animate the player's walk from it (protocol::input_update).
        if let Some(keys) = keys.as_i64().filter(|keys| (0..=MAX_KEYS).contains(keys))
            && self.keys != Some(keys)
        {
            self.keys = Some(keys);
            answer.others.push((
                vec![protocol::input_update(context.entity, keys)],
                Delivery::Reliable,
            ));
        }
        let relay = match self.facing {
            Some((last, _)) if last.to_bits() == yaw.to_bits() => false,
            Some((_, at)) => context.now.saturating_duration_since(at) >= FACING_INTERVAL,
            None => true,
        };
        if relay {
            self.facing = Some((yaw, context.now));
            answer.others.push((
                vec![protocol::rotation_local(context.entity, yaw)],
                Delivery::Lossy,
            ));
        }
        if self.kept_yaw.replace(yaw.to_bits()) != Some(yaw.to_bits()) {
            answer.facing = Some(yaw);
        }
        Some(answer)
    }

    /// `EnableWingsMovement`: the player glides, conveyance kind 2, until the next
    /// `DisableWingsMovement` (s7-net-events section 15 item 1); while it glides already, as after
    /// the wings' `SetClientMounted`, the others get the event alone.
    fn enable_wings(&mut self, entity: u64) -> Answer {
        let mut answer = Answer::for_others(
            vec![protocol::wings_movement(entity, true)],
            Delivery::Lossy,
        );
        if self.before_glide.is_some() {
            return answer;
        }
        let before = *self.before_glide.insert(self.ride);
        // From a conveyance the others keep its slot (OBSERVED: kind 2 alone in every dragon
        // take-off's update); from foot they get the wings' 13.
        answer.extend(self.ride_on(
            entity,
            Ride {
                kind: protocol::WINGS_KIND,
                slot: before.slot.is_none().then_some(protocol::WINGS_SLOT),
            },
        ));
        answer
    }

    /// `DisableWingsMovement`: while gliding, the conveyance before the glide comes back; otherwise
    /// a jump begins, whose relay carries this event.
    fn disable_wings(&mut self, entity: u64) -> Answer {
        let Some(before) = self.before_glide.take() else {
            return Answer::default();
        };
        let mut answer = Answer::for_others(glide_end(entity), Delivery::Lossy);
        if before == Ride::ON_FOOT {
            self.set_hide_reason(protocol::CONVEYANCE_HIDE_REASON, false);
        }
        answer.extend(self.ride_on(entity, before));
        answer
    }

    /// Whether its move at `now` is excused from the movement checks (`host`'s `motion`).
    pub(super) fn excuses(&self, now: Instant) -> bool {
        self.excused_until.is_some_and(|until| now <= until)
    }

    /// A `MovementUpdate` of the player's: when it stands still on the vertical (velocity y 0)
    /// while a jump of its is not ended, the jump landed, `LandedJumpWithId` to it and the others
    /// (INFERRED from the captures: 24 of 31 jumps never ended got one, against 10 of 1,026 ended
    /// jumps; a grounded update after the begin picks 21 of 22 such landings).
    /// In a cave (`cave`), a grounded update after one in the air is also the cave's landing
    /// ([`geode::Ask::Landed`]).
    pub(super) fn landed(&mut self, entity: u64, velocity: [f32; 3], cave: bool) -> Option<Answer> {
        let was_airborne = std::mem::replace(&mut self.airborne, velocity[1] != 0.0);
        if velocity[1] != 0.0 {
            return None;
        }
        let touchdown = (cave && was_airborne).then(|| Answer {
            geode: vec![geode::Ask::Landed],
            ..Answer::default()
        });
        let Some(jump) = self.open_jump.take() else {
            return touchdown;
        };
        let landed = protocol::jump_landed(entity, jump);
        let mut answer = Answer {
            own: vec![vec![landed.clone()]],
            ..Answer::for_others(vec![landed], Delivery::Lossy)
        };
        if let Some(touchdown) = touchdown {
            answer.extend(touchdown);
        }
        Some(answer)
    }

    /// `SetClientMounted (uint state, int slot)`: state 0 dismounts, any other mounts the
    /// conveyance of `slot`, the wings' a glide from foot (OBSERVED 2 of 2 with its
    /// `EnableWingsMovement`; FACT `FUN_140260b30`); reason 1 of the hide mask follows (OBSERVED:
    /// the client sends `HideEquipmentSlot (0, 2, 1)` with every mount). The mount of a
    /// conveyance form begun last is told to the player alone.
    fn set_client_mounted(&mut self, entity: u64, params: &[Param]) -> Option<Answer> {
        let [state, slot, ..] = params else {
            return None;
        };
        let (state, slot) = (state.as_i64()?, slot.as_i64()?);
        let ride = if state == 0 {
            Ride::ON_FOOT
        } else {
            let Some(kind) = protocol::conveyance_kind(slot) else {
                debug!(
                    slot,
                    "SetClientMounted names a slot trvd knows no conveyance for; ignored"
                );
                self.note("desync", "unknown_mount");
                return Some(Answer::default());
            };
            Ride {
                kind,
                slot: Some(slot),
            }
        };
        let wings = ride.slot == Some(protocol::WINGS_SLOT);
        // A glide this ends goes as it goes at a jump: the gliding 0x1EA off to the others.
        let mut answer = if self.before_glide.is_some() && !wings {
            Answer::for_others(vec![protocol::glide_off(entity)], Delivery::Lossy)
        } else {
            Answer::default()
        };
        self.before_glide = wings.then_some(Ride::ON_FOOT);
        self.mounted = state != 0;
        self.set_hide_reason(protocol::CONVEYANCE_HIDE_REASON, state != 0);
        // A conveyance form's mount is told to its player alone: its no-ride, at once, takes the
        // client off, which the others then hear as on foot ([`Actions::unseat`]).
        let unseen = std::mem::take(&mut self.form_ride) && state != 0 && !wings;
        let mut ridden = self.ride_on(entity, ride);
        if unseen {
            ridden.others.clear();
        }
        answer.extend(ridden);
        Some(answer)
    }

    /// While a no-ride holds, the ride or glide the player is on ends, as `DisableWingsMovement`
    /// and `SetClientMounted (0)` end them; `None` on foot. Its client dismounts on its own (FACT
    /// `FUN_140771e20`) and mostly says so (OBSERVED 4 of 5, client-crashes.md section 3), which
    /// then finds it on foot.
    fn unseat(&mut self, entity: u64) -> Option<Answer> {
        if self.ride == Ride::ON_FOOT && self.before_glide.is_none() {
            return None;
        }
        let mut answer = Answer::default();
        if self.before_glide.take().is_some() {
            answer = Answer::for_others(glide_end(entity), Delivery::Lossy);
        }
        self.set_hide_reason(protocol::CONVEYANCE_HIDE_REASON, false);
        answer.extend(self.ride_on(entity, Ride::ON_FOOT));
        Some(answer)
    }

    /// Whether the player rides or glides on a kind of `barred` (a bit each).
    fn ride_barred(&self, barred: u8) -> bool {
        let before = self.before_glide.map(|ride| ride.kind);
        bars(barred, self.ride.kind) || before.is_some_and(|kind| bars(barred, kind))
    }

    /// While a no-ride holds, or the kind is barred, `SetClientMounted` and `EnableWingsMovement`:
    /// the player stays on foot, told to its own client alone.
    fn stay_on_foot(&mut self, entity: u64) -> Answer {
        self.form_ride = false;
        self.set_hide_reason(protocol::CONVEYANCE_HIDE_REASON, false);
        let mut answer = self.ride_on(entity, Ride::ON_FOOT);
        answer.others.clear();
        answer
    }

    /// The player rides `ride` now: the hide mask to the player, and the conveyance with its slot
    /// and the hide mask to the others. The player's client is told no kind: it picks its own
    /// every frame and adds the conveyance's speed when the kind it picks changes (FACT
    /// `FUN_1406f9af0`, `FUN_1407717f0`), so a kind told before that pass leaves the speed out
    /// (the rig's A/B, docs/flows.md: a mount begun during an attack, every glide from foot).
    fn ride_on(&mut self, entity: u64, ride: Ride) -> Answer {
        self.ride = ride;
        self.mounted &= ride != Ride::ON_FOOT;
        Answer {
            own: vec![vec![protocol::hide_mask_update(entity, self.hide_mask)]],
            others: vec![(
                vec![protocol::conveyance_update(
                    entity,
                    ride.kind,
                    ride.slot,
                    self.hide_mask,
                )],
                Delivery::Reliable,
            )],
            ..Answer::default()
        }
    }

    /// `HideEquipmentSlot (int slot, uint hide, int reason)`: the reason's bit of the slot's hide
    /// flags is set (hide not 0; OBSERVED 2) or cleared, and the slot's flags go to the player and
    /// the others: the weapon's (slot 0) as the hide mask, another slot's as its element of 0x84
    /// field 2 (the client hides the banner's, 33, too; FACT `FUN_1407c1db0`). A slot past the
    /// equipment's 53 is not read. While a no-ride holds (`blocked`), the weapon's conveyance
    /// reason stays clear, told to the player alone.
    fn hide_equipment_slot(
        &mut self,
        entity: u64,
        params: &[Param],
        blocked: bool,
    ) -> Option<Answer> {
        let [slot, hide, reason, ..] = params else {
            return None;
        };
        let (slot, hide, reason) = (slot.as_i64()?, hide.as_i64()?, reason.as_i64()?);
        if !(1..=MAX_HIDE_REASON).contains(&reason) || reason.count_ones() != 1 {
            return None;
        }
        let slot = u64::try_from(slot)
            .ok()
            .filter(|slot| *slot < EQUIPMENT_SLOTS)?;
        let update = if slot == 0 {
            if blocked && reason == protocol::CONVEYANCE_HIDE_REASON {
                let update = protocol::hide_mask_update(entity, self.hide_mask);
                return Some(Answer::for_player(update));
            }
            self.set_hide_reason(reason, hide != 0);
            protocol::hide_mask_update(entity, self.hide_mask)
        } else {
            let mask = self.slot_masks.entry(slot).or_default();
            if hide != 0 {
                *mask |= reason;
            } else {
                *mask &= !reason;
            }
            protocol::slot_hide_update(entity, slot, *mask)
        };
        Some(Answer {
            own: vec![vec![update.clone()]],
            others: vec![(vec![update], Delivery::Reliable)],
            ..Answer::default()
        })
    }

    /// `SetMode (int mode)`: the player switched its quick-slot mode (1 build, 0 adventure); the
    /// player and the others get the quick-slot component with the mode (OBSERVED, s7-net-events
    /// section 10; the 0x84 hide mask goes with the `HideEquipmentSlot` of the same frame), and
    /// the world its mode for its conditions, through an inbox that never drops it.
    fn set_mode(&mut self, entity: u64, params: &[Param]) -> Option<Answer> {
        let mode = params.first()?.as_i64()?;
        if !(0..=MAX_QUICK_SLOT_MODE).contains(&mode) {
            return None;
        }
        self.mode = mode;
        let update = protocol::build_mode_update(entity, mode);
        Some(Answer {
            own: vec![vec![update.clone()]],
            others: vec![(vec![update], Delivery::Reliable)],
            inputs: vec![AbilityInput::Mode(mode)],
            ..Answer::default()
        })
    }

    /// `SetFixtureQuickSlotAndMode (int slot)` as the authority takes it (FACT `FUN_140789360`):
    /// with no fixture slot held, the inventory slot `slot` becomes it and the selected slot and
    /// the mode becomes build, the player getting 0x5E with all three
    /// ([`protocol::fixture_slot_update`]), the others and the inbox the mode as `SetMode`'s; -1
    /// with one held empties both, told to the player. Anything else changes nothing. The exe's
    /// look at the slot's item (no type 3, a build-mode item, no Geode one) and its clearing of
    /// the quick slots that name the slot are left out (ours): the client asked for what it shows.
    fn set_fixture_slot(&mut self, entity: u64, params: &[Param]) -> Option<Answer> {
        let slot = params.first()?.as_i64()?;
        match self.fixture_slot {
            None if slot >= 0 && i32::try_from(slot).is_ok() => {
                (self.fixture_slot, self.mode) = (Some(slot), BUILD_MODE);
                let own = protocol::fixture_slot_update(entity, Some(BUILD_MODE), slot);
                let others = protocol::build_mode_update(entity, BUILD_MODE);
                Some(Answer {
                    own: vec![vec![own]],
                    others: vec![(vec![others], Delivery::Reliable)],
                    inputs: vec![AbilityInput::Mode(BUILD_MODE)],
                    ..Answer::default()
                })
            }
            Some(_) if slot == -1 => {
                self.fixture_slot = None;
                let own = protocol::fixture_slot_update(entity, None, -1);
                Some(Answer {
                    own: vec![vec![own]],
                    ..Answer::default()
                })
            }
            _ => None,
        }
    }

    /// Keeps what the interaction `counter` holds, for its item RPCs; the oldest of more than
    /// [`MAX_HELD`] is forgotten.
    fn hold(&mut self, counter: i64, held: Held) {
        self.held.retain(|(kept, _)| *kept != counter);
        if self.held.len() >= MAX_HELD {
            self.held.pop_front();
        }
        self.held.push_back((counter, held));
    }

    /// What the interaction `counter` holds, if it is one of the last [`MAX_HELD`].
    fn held(&self, counter: Option<i64>) -> Option<&Held> {
        let counter = counter?;
        self.held
            .iter()
            .rev()
            .find(|(kept, _)| *kept == counter)
            .map(|(_, held)| held)
    }

    fn set_hide_reason(&mut self, reason: i64, hidden: bool) {
        if hidden {
            self.hide_mask |= reason;
        } else {
            self.hide_mask &= !reason;
        }
    }

    /// `BeginOrQueueInteraction (i64 subject, i64 counter, string path)`: the others see it begin;
    /// trvd serves conveyances and the recall to the hub, and cancels everything else (module
    /// docs). An ability the engine runs goes to the inbox alone ([`Actions::engine_begin`]); every
    /// other begin also goes there, as an `Other`.
    fn begin_interaction(&mut self, context: &Context<'_>, params: &[Param]) -> Option<Answer> {
        let [subject, counter, path, ..] = params else {
            return None;
        };
        let (subject, counter) = (subject.as_i64()?, counter.as_i64()?);
        let path = path.as_text()?;
        let entity = context.entity;
        let text = std::str::from_utf8(path).ok();
        if context.engine.predicts(path) {
            if self.throws.len() >= MAX_HELD {
                self.throws.pop_front();
            }
            self.throws.push_back(subject);
        }
        if let Some(melee) = context.engine.picker(path) {
            return Some(self.picker_begin(subject, counter, path, melee));
        }
        if let Some(hit) = context.engine.runs(path) {
            return Some(self.engine_begin(subject, counter, path, hit));
        }
        if context.engine.swings(path) {
            let mut answer = self.engine_begin(subject, counter, path, ShotHit::Full);
            answer.swing_begin = self.melee_begin(counter, path, context.now);
            return Some(answer);
        }
        // A conveyance's begin toggles the others' copies of the rider's mount state (FACT
        // `FUN_140773730`), so a lost one would leave them showing the opposite from then on.
        let conveys = context.engine.conveys(path);
        let delivery = if conveys {
            Delivery::Reliable
        } else {
            Delivery::Lossy
        };
        // One of a kind its world bars is told to no one else: its ride never comes, refused to
        // its player alone (a delve's cancel, `host::delves::rules`; a match's `SetClientMounted`
        // on foot, `stay_on_foot`), so the toggle would stay with them.
        let barred = self.rides.as_ref().map_or(0, Inbox::world_barred);
        let item = text.and_then(|path| context.items.get(path));
        // Nor is a conveyance form's mount, whose rider stands in the form on foot
        // (`host::forms`), nor any conveyance while a held no-ride keeps it on foot (the form's
        // way out among them): the toggle would seat its form on the mount for the others.
        let form = context.engine.form_mount(path);
        let blocked = self.rides.as_ref().map_or(0, Inbox::barred_rides);
        let unseen = form || (conveys && blocked == libretrv_world::minigame::ALL_RIDES);
        if conveys {
            self.form_ride = form;
        }
        let mut answer = if unseen || item.is_some_and(|item| rides_barred(item, barred)) {
            Answer::default()
        } else {
            Answer::for_others(vec![protocol::begin_interaction(entity, subject)], delivery)
        };
        let served = if path.is_empty() {
            // A world interactive: the target is the spawned entity, the path empty (OBSERVED,
            // all 32 of S1, s7-action-content section 3.3). The world host knows which entities
            // are chests, whose window the client opens itself (INFERRED, gear-inventory.md
            // section 4.1), and cancels the rest.
            answer.interactive = Some((subject, counter));
            true
        } else if path.starts_with(POLE_PREFIX) && path.len() <= MAX_PATH {
            // A fishing pole: the world host checks it is the bar's slot-27 pole, and the fishing
            // runs its cast or reel.
            self.hold(counter, Held::Pole { item: subject });
            let pole = prefab_key(&String::from_utf8_lossy(path));
            let begin = FishInput::Begin {
                // The id's eight bytes as they are.
                item: subject as u64,
                counter,
                pole,
                owned: Vec::new(),
                bite: 1.0,
            };
            answer.inputs.push(AbilityInput::Fish(begin));
            true
        } else if context.engine.conveys(path) {
            // SetClientMounted, in the same frame, does the mounting.
            self.schedule(
                context.now + COOLDOWN_AFTER_USE,
                Due::Cooldown(Bytes::copy_from_slice(path)),
            );
            true
        } else if path[..] == *REVIVER_PATH {
            // The revive: its 0x182 names the tombstone (`SetTarget`), and its channel's end
            // raises it (libretrv_world's `revive`).
            self.drop_revive();
            self.reviving = Some((counter, None));
            let channel = Self::revive_channel(context.prefabs);
            self.schedule(context.now + channel, Due::Revive { counter })
        } else if path[..] == *HOMEWORLD_PATH {
            let due = match context.home {
                Some(to) => Due::Teleport { counter, to },
                None => Due::Recall { counter },
            };
            self.schedule(context.now + HOMEWORLD_CHANNEL, due)
        } else if text.is_some_and(|item| {
            let def = context.items.get(item);
            let tends = def.is_some_and(|def| def.watering.is_some() || def.insta_grower.is_some());
            tends || (context.keys.iter()).any(|key| key.eq_ignore_ascii_case(item))
        }) {
            // A key, which a vault near may take (libretrv_world::locks), or a watering can or the
            // Insta-Grower, whose hold the world host ends; the
            // subject is the item.
            self.hold(counter, Held::Key);
            answer.interactive = Some((subject, counter));
            true
        } else if text.is_some_and(|item| {
            let def = context.items.get(item);
            def.is_some_and(|def| {
                def.lockbox.is_some() || def.club_card.is_some() || def.dragon_soul.is_some()
            })
        }) {
            // A lockbox: the client opens its window and sends an `Upgrade` per open
            // (crate::world::game); the official server sent nothing for the begin (OBSERVED). A
            // Club Card: the client prompts for the club's name and sends `Consume` with it
            // (FACT `FUN_140230a30`, `FUN_1402308f0`; crate::clubs). A dragon soul: the client
            // sends `Consume` on its 0x25A with the begin, which the official server left
            // unanswered (OBSERVED 4 of 4, the hub golden; crate::world::game).
            true
        } else if text.is_some_and(|item| {
            let def = context.items.get(item);
            let used = def.is_some_and(|def| {
                context.lootboxes.ring_box(context.prefabs, def)
                    || libretrv_world::lootbox::donated(context.prefabs, def)
                    || boosts::boost(context.prefabs, context.loot_tags, def).is_some()
                    || boosts::effect_use(context.prefabs, context.loot_tags, def)
                    || baits::bait(context.prefabs, def).is_some()
                    || def.experience_coin.is_some()
                    || def.title_item.is_some()
                    || def.adventure.is_some()
                    || boosts::potion(def)
            });
            used || gearcraft::item_roots(context.recipes, context.items, item).is_some()
        }) {
            // A ring box, a donation or weekly net box, a boost, a mysticism potion, an item used
            // by its effects, a bait, an experience coin, a title item, an adventure crystal or a
            // gearcraft item: its use alone uses it up (lootbox, shop, fishing and progression
            // designs; the crystal FACT `FUN_1405f6130`; the effects' FACT `FUN_140675090`; the
            // title item's use, as the coin's, the class's own `FUN_1405e81a0`, INFERRED its
            // begin).
            answer.used = Some((subject, counter));
            true
        } else if let Some(store) =
            text.and_then(|item| context.items.get(item)?.store_item.as_ref())
        {
            // A coin: the client opens its store page (OBSERVED, S1's class coin). An unlocker:
            // its product, which opens its window (OBSERVED, the mana unlocker's); the world host
            // answers its Grant.
            match store {
                StoreItem::Coin(_) => true,
                StoreItem::Unlocker { category, product } => {
                    match context.catalog.and_then(|c| c.loaded(category, product)) {
                        Some(product) => {
                            let loaded = protocol::product_loaded(entity, subject, product);
                            answer.own.push(vec![loaded]);
                            true
                        }
                        None => false,
                    }
                }
            }
        } else if let Some(name) = (text.filter(|_| path.len() <= MAX_PATH))
            .and_then(|item| context.items.get(item)?.framework.as_deref())
        {
            // A framework: SetPlacement names its cell (crate::world::build).
            let (item, name) = (
                Bytes::copy_from_slice(path),
                build::framework_name(name).to_owned(),
            );
            self.hold(counter, Held::Framework { item, name });
            true
        } else if path.len() <= MAX_PATH
            && text.is_some_and(|item| context.objects.item(item).is_some())
        {
            // An object from the inventory (some live under placeable/block/): SetPlacement names
            // its cell (crate::world::build).
            self.hold(counter, Held::Object(Bytes::copy_from_slice(path)));
            true
        } else if path.len() <= MAX_PATH
            && (path.starts_with(BLOCK_ITEM_PREFIX)
                || build::item_block(context.blocks, path)
                    .is_some_and(|block| context.blocks.body(block).is_some()))
        {
            // A block from the inventory, one whose cell carries a body too (a seed, a fishing
            // pool): SetPlacement names where (crate::world::build).
            self.hold(counter, Held::Block(Bytes::copy_from_slice(path)));
            true
        } else if path[..] == *net_event::DELETE_BLOCK_ITEM.as_bytes() {
            self.hold(counter, Held::BlockTool);
            true
        } else if context.engine.launches(path) {
            // A conveyance's launcher the engine cannot run, a dragon's under abilities/ too.
            false
        } else if path.starts_with(CLASS_ABILITY_PREFIX) && path.len() <= MAX_PATH {
            // Mining abilities hit blocks as the block tool does (s7-action-content section 2.3).
            self.hold(counter, Held::BlockTool);
            answer.swing_begin = self.melee_begin(counter, path, context.now);
            true
        } else {
            path.starts_with(ABILITY_ITEM_PREFIX)
        };
        if !served {
            let cancel = protocol::cancel_interaction(entity, counter);
            answer.own.push(vec![cancel.clone()]);
            answer.others.push((vec![cancel], Delivery::Lossy));
        }
        // It interrupts what the engine runs and takes the counter, whatever trvd answered: the
        // client began it on its own. The path (a held 0x5C's s1.f6 reads its tags) is capped at
        // MAX_PATH; the host fills in its slot type on the bar.
        let path = &path[..path.len().min(MAX_PATH)];
        let path = String::from_utf8_lossy(path).into_owned();
        let slot_type = None;
        answer.inputs.push(AbilityInput::Other {
            counter,
            path,
            slot_type,
        });
        Some(answer)
    }

    /// The begin of an ability the engine runs, of the item `item`, its shots hitting as `hit`
    /// says: to the inbox, with no swing, strike or relay of its own (module docs). Its
    /// interaction holds [`Held::Engine`], whose block RPCs are the block tool's, as a class
    /// ability's are.
    fn engine_begin(&mut self, item: i64, counter: i64, path: &[u8], hit: ShotHit) -> Answer {
        self.hold(counter, Held::Engine { item });
        Answer::for_inbox(AbilityInput::Begin {
            // The id's eight bytes as they are.
            item: item as u64,
            counter,
            path: String::from_utf8_lossy(path).into_owned(),
            hit,
        })
    }

    /// The begin of a picker the engine runs: to the inbox under its own id and path, with no
    /// relay of its own, as [`Actions::engine_begin`]; one with a melee variant also asks the world
    /// host, which alone knows the weapon, whether it swings ([`Answer::picker_begin`]).
    fn picker_begin(&mut self, item: i64, counter: i64, path: &[u8], melee: bool) -> Answer {
        let mut answer = self.engine_begin(item, counter, path, ShotHit::Full);
        self.hold(counter, Held::Picked);
        answer.picker_begin = melee.then(|| (counter, item, Bytes::copy_from_slice(path)));
        answer
    }

    /// The class ability `path`'s interaction `counter`, open from `now`, swings: a basic attack's
    /// while held ([`Swings`]), any other's once ([`AbilityStrike`]). Its counter and path, for
    /// the world host's plan ([`Answer::swing_begin`]), unless [`MAX_TIMERS`] strikes wait.
    fn melee_begin(&mut self, counter: i64, path: &[u8], now: Instant) -> Option<(i64, Bytes)> {
        self.open(counter, Bytes::copy_from_slice(path), now);
        if is_basic_attack(path) {
            self.swings = Some(Swings::waiting(counter, now));
        } else if self.ability_strikes.len() < MAX_TIMERS {
            self.ability_strikes.push(AbilityStrike {
                counter,
                began: now,
                timing: Timing::Waiting,
            });
        } else {
            self.note("misuse", "timers_full");
            return None;
        }
        Some((counter, Bytes::copy_from_slice(path)))
    }

    /// The class ability `path`'s interaction `counter` is open from `now`.
    fn open(&mut self, counter: i64, path: Bytes, now: Instant) {
        self.ability_paths.retain(|(kept, _)| *kept != counter);
        if self.ability_paths.len() >= MAX_HELD {
            self.ability_paths.pop_front();
        }
        self.ability_paths.push_back((counter, path));
        self.open_ability = Some((counter, now));
    }

    /// The world host's answer to a picker's begin at `began`: its melee item swings on the
    /// interaction `counter` and hits as that item, while held as a basic attack's do, else once
    /// as a class ability's ([`PickedSwings::held`]).
    pub(super) fn swing_picked(&mut self, counter: i64, picked: PickedSwings, began: Instant) {
        self.open(counter, picked.path, began);
        if picked.held {
            self.swings = Some(Swings::waiting(counter, began));
        } else if self.ability_strikes.len() < MAX_TIMERS {
            self.ability_strikes.push(AbilityStrike {
                counter,
                began,
                timing: Timing::Waiting,
            });
        }
        self.set_plan(counter, picked.plan);
    }

    /// The world host took back the interaction `counter`: its swings and strike stop at once.
    pub(super) fn stop_swings(&mut self, counter: i64) {
        self.swings.take_if(|swings| swings.counter == counter);
        self.ability_strikes
            .retain(|strike| strike.counter != counter);
    }

    /// Whether the interaction `counter` is one the engine runs, of the last [`MAX_HELD`].
    fn engine_runs(&self, counter: i64) -> bool {
        matches!(
            self.held(Some(counter)),
            Some(Held::Engine { .. } | Held::Picked)
        )
    }

    /// Whether an item RPC of `item` with `counter` belongs to an ability the engine runs: its
    /// counter is one, or its item began one, since the client sends counter 0 when the combat
    /// input is not on the item (docs/research/abilities-icemage.md section 3.3).
    fn engine_item(&self, item: Option<i64>, counter: i64) -> bool {
        self.engine_runs(counter)
            || self.held.iter().any(
                |(_, held)| matches!(held, Held::Engine { item: began } if Some(*began) == item),
            )
    }

    /// `EndOrQueueInteraction (i64 counter, string path)`: a teleport waiting for the end of the
    /// channel `counter` names is called off, the swings of the basic attack it names stop after
    /// [`SWING_GRACE`], a key's use it names goes to the world host, and the others see the
    /// interaction end. The end of an interaction the engine runs goes to the inbox alone, with
    /// when its melee slow comes off ([`Actions::slow_until`]).
    fn end_interaction(&mut self, context: &Context<'_>, params: &[Param]) -> Option<Answer> {
        let counter = params.first()?.as_i64()?;
        if self.engine_runs(counter) {
            // libretrv-world keeps the path but never reads it: one longer than a path goes empty.
            let path = params
                .get(1)
                .and_then(Param::as_text)
                .filter(|path| path.len() <= MAX_PATH)
                .unwrap_or_default();
            let until = self.slow_until(counter, context.now);
            self.release_swings(context.now, counter);
            return Some(Answer::for_inbox(AbilityInput::End {
                counter,
                path: String::from_utf8_lossy(path).into_owned(),
                until: until.map(Instant::into_std),
            }));
        }
        self.end_revive(counter, context.now);
        self.timers.retain(|timer| {
            !matches!(
                timer.due,
                Due::Teleport { counter: waiting, .. } | Due::Recall { counter: waiting }
                    if waiting == counter
            )
        });
        self.release_swings(context.now, counter);
        let mut answer = Answer::for_others(
            vec![protocol::end_interaction(context.entity)],
            Delivery::Lossy,
        );
        answer.key_end = (self.held(Some(counter)) == Some(&Held::Key)).then_some(counter);
        if let Some(Held::Pole { .. }) = self.held(Some(counter)) {
            answer
                .inputs
                .push(AbilityInput::Fish(FishInput::End { counter }));
        }
        Some(answer)
    }

    /// When the melee slow of the interaction `counter`, ended at `now`, comes off: the next-swing
    /// point of its swing in progress, the moment [`Actions::attacks`] would begin the next swing,
    /// for a held attack's swings or a class ability's strike timed by their plan; `None` without
    /// one.
    fn slow_until(&self, counter: i64, now: Instant) -> Option<Instant> {
        let point = |plan: &SwingPlan, variant: usize, start: Instant| {
            let swing = plan.variants.get(variant)?;
            let next = start + animation_time(swing.next_at.max(MIN_SWING), swing.rate);
            Some((next, swing.after))
        };
        let swings = self
            .swings
            .as_ref()
            .filter(|swings| swings.counter == counter);
        if let Some(Timing::Animated {
            plan,
            variant,
            start,
            ..
        }) = swings.map(|swings| &swings.timing)
        {
            let (mut start, mut variant) = (*start, *variant);
            for _ in 0..MAX_HITS_AT_ONCE {
                let (next, after) = point(plan, variant, start)?;
                if next > now {
                    return Some(next);
                }
                (start, variant) = (next, after);
            }
            return None;
        }
        let strike = self.ability_strikes.iter().find(|s| s.counter == counter)?;
        let Timing::Animated {
            plan,
            variant,
            start,
            ..
        } = &strike.timing
        else {
            return None;
        };
        let (next, _) = point(plan, *variant, *start)?;
        (next > now).then_some(next)
    }

    /// The interaction `counter` ended at `now`: its swings stop as [`Swings`] says.
    fn release_swings(&mut self, now: Instant, counter: i64) {
        if let Some(swings) = self.swings.as_mut()
            && swings.counter == counter
        {
            // A click ends 0.05 to 0.1 s after its begin, before the first swing is due; it
            // swings once (OBSERVED: holds from 0.07 s, a hit 0.14 s after a release).
            swings.until = swings.until.min((now + SWING_GRACE).max(swings.first));
            swings.ended.get_or_insert(now);
        }
        if self.open_ability.is_some_and(|(open, _)| open == counter) {
            self.open_ability = None;
        }
    }

    /// `ReceiveItemRPCFromClient (i64 item, string rpc, int component, i64 counter, string
    /// payload)`: a `SetProjectileOrigin` whose payload reads `(vec3f origin, vec3f direction, ...)`
    /// is a shot (module docs) when a class ability's interaction is open, at most
    /// [`SHOTS_PER_SECOND`]; the swings or strike of its interaction are dropped, since the shot
    /// is how that ability hits. A `SetProjectileOrigin` or a `SetDirection (vec3f direction,
    /// vec3f target)` of an ability the engine runs ([`Actions::engine_item`]) goes to the inbox
    /// instead, as a shot or an aim, and never strikes, as does its teleport's `SetPositionTarget
    /// (vec3f target, vec3f position)` on 0x78 (60) and its breath's `SetProjectileOriginAndFire
    /// (vec3f origin, vec3f direction)` on 0x198 (204). Any other `SetProjectileOrigin` on one of
    /// [`DRAWING_COMPONENTS`] also goes to the inbox as a shot, past the cap and outside an ability
    /// too, for the draw the client made ([`Answer::draws`]), and a launcher's (273) does nothing
    /// more. A held pole's RPCs on 256 go to the inbox for the fishing ([`Actions::pole_rpc`]).
    /// Every other RPC gets nothing, its name logged once.
    fn item_rpc(&mut self, context: &Context<'_>, params: &[Param]) -> Answer {
        let [item, rpc, component, counter, payload, ..] = params else {
            self.rpc_outcome = Some(Outcome::Dropped("param_shape"));
            return Answer::default();
        };
        let (Some(rpc), Some(payload)) = (rpc.as_text(), payload.as_text()) else {
            self.rpc_outcome = Some(Outcome::Dropped("param_shape"));
            return Answer::default();
        };
        if component.as_i64() == Some(i64::from(net_event::POLE_COMPONENT))
            && let Some(input) = self.pole_rpc(item.as_i64(), rpc, payload)
        {
            return Answer::for_inbox(AbilityInput::Fish(input));
        }
        if component.as_i64() == Some(net_event::REVIVER_COMPONENT) {
            self.reviver_rpc(rpc, counter.as_i64(), payload);
            return Answer::default();
        }
        let throwers = [
            THROWER_RPC_COMPONENT,
            CHARGED_THROW_RPC_COMPONENT,
            NET_RPC_COMPONENT,
        ];
        if rpc[..] == *net_event::SET_AIM_DIRECTION_AND_FIRE.as_bytes()
            && component.as_i64().is_some_and(|on| throwers.contains(&on))
        {
            return self.throw_rpc(context, item.as_i64(), counter.as_i64(), payload);
        }
        if rpc[..] == *net_event::VERIFY_SLOT.as_bytes()
            && component.as_i64() == Some(net_event::PICKER_COMPONENT)
            && let Some(counter) = counter.as_i64()
            && self.held(Some(counter)) == Some(&Held::Picked)
        {
            let params = build::payload_params(payload);
            let slot = params.and_then(|p| p.first()?.as_i64());
            return slot.map_or_else(Answer::default, |slot| {
                Answer::for_inbox(AbilityInput::Verify { counter, slot })
            });
        }
        if rpc[..] == *net_event::SET_POSITION_TARGET.as_bytes()
            && component.as_i64() == Some(i64::from(net_event::LEAP_COMPONENT))
            && let Some(counter) = counter.as_i64()
            && self.engine_item(item.as_i64(), counter)
        {
            let input =
                two_vectors(payload).map(|(target, position)| AbilityInput::PositionTarget {
                    counter,
                    target,
                    position,
                });
            return input.map_or_else(Answer::default, Answer::for_inbox);
        }
        if rpc[..] == *net_event::SET_PROJECTILE_ORIGIN_AND_FIRE.as_bytes()
            && component.as_i64() == Some(net_event::BREATH_COMPONENT)
            && let Some(item) = item.as_i64()
            && let Some(counter) = counter.as_i64()
            && self.engine_item(Some(item), counter)
        {
            let input = two_vectors(payload).map(|(origin, direction)| AbilityInput::Breath {
                // The id's eight bytes as they are.
                item: item as u64,
                path: String::new(),
                counter,
                origin,
                direction,
            });
            return input.map_or_else(Answer::default, Answer::for_inbox);
        }
        let shot = rpc[..] == *net_event::SET_PROJECTILE_ORIGIN.as_bytes();
        let aim = rpc[..] == *net_event::SET_DIRECTION.as_bytes();
        if aim
            && component.as_i64() == Some(net_event::BLINK_COMPONENT)
            && let Some(counter) = counter.as_i64()
            && self.engine_item(item.as_i64(), counter)
        {
            let input =
                one_vector(payload).map(|direction| AbilityInput::Blink { counter, direction });
            return input.map_or_else(Answer::default, Answer::for_inbox);
        }
        if (shot || aim)
            && let Some(counter) = counter.as_i64()
            && self.engine_item(item.as_i64(), counter)
        {
            // FACT, both layouts (docs/research/abilities-icemage.md section 3.3); one in another
            // layout is dropped.
            let input = two_vectors(payload).map(|(first, second)| {
                if shot {
                    shot_input(item.as_i64(), component.as_i64(), counter, first, second)
                } else {
                    AbilityInput::Aim {
                        counter,
                        direction: first,
                        target: second,
                    }
                }
            });
            let mut answer = input.map_or_else(Answer::default, Answer::for_inbox);
            // A picked use's shot names the item its client plays, which the world host compares
            // with its pick. Its counter is required (INFERRED: the Boomeranger's picked RPCs held
            // it 99 of 99).
            if shot
                && self.held(Some(counter)) == Some(&Held::Picked)
                && let (false, Some(item)) = (answer.inputs.is_empty(), item.as_i64())
            {
                let path = String::new();
                // The id's eight bytes as they are.
                let retier = AbilityInput::Retier {
                    counter,
                    item: item as u64,
                    path,
                };
                answer.inputs.insert(0, retier);
            }
            return answer;
        }
        if shot {
            let vectors = two_vectors(payload);
            let drawing = component
                .as_i64()
                .is_some_and(|c| DRAWING_COMPONENTS.contains(&c));
            // The client drew for it, past the cap and outside an ability too.
            let draws = match (drawing, vectors, counter.as_i64()) {
                (true, Some((origin, direction)), Some(counter)) => {
                    let (item, component) = (item.as_i64(), component.as_i64());
                    vec![shot_input(item, component, counter, origin, direction)]
                }
                _ => Vec::new(),
            };
            // A launcher's shot runs on the engine or not at all, never as a class ability's.
            if component.as_i64() == Some(net_event::LAUNCHER_COMPONENT) {
                return Answer {
                    draws,
                    ..Answer::default()
                };
            }
            if let Some((origin, direction)) = vectors
                && self.take_shot(context.now)
            {
                if let Some(counter) = counter.as_i64() {
                    if self
                        .swings
                        .as_ref()
                        .is_some_and(|swings| swings.counter == counter)
                    {
                        self.swings = None;
                    }
                    self.ability_strikes
                        .retain(|waiting| waiting.counter != counter);
                }
                let counter = counter.as_i64().or(self.open_ability.map(|(open, _)| open));
                let ability = counter.and_then(|counter| self.ability_path(counter));
                return Answer {
                    strikes: vec![Attack {
                        strike: Strike::Shot { origin, direction },
                        ability,
                        counter,
                        timed: None,
                    }],
                    draws,
                    ..Answer::default()
                };
            }
            return Answer {
                draws,
                ..Answer::default()
            };
        }
        if let Some(served) = self.build_rpc(rpc, counter.as_i64(), payload) {
            return served;
        }
        self.rpc_outcome = Some(Outcome::NotServed);
        let name = String::from_utf8_lossy(rpc);
        if self.rpc_names.len() < MAX_RPC_NAMES
            && name.len() <= MAX_PATH
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            && self.rpc_names.insert(name.clone().into_owned())
        {
            debug!(rpc = %name, "item RPC not served");
        }
        Answer::default()
    }

    /// A fishing pole's item RPC on 0x200 of a pole `item` a begin held: `SetClientCasting (bool)`
    /// or `SetAimDirection (vec3f aim)` (FACT `FUN_1406d5cb0`, `FUN_1406d54f0`); `None` for another
    /// RPC, item or layout.
    fn pole_rpc(&self, item: Option<i64>, rpc: &[u8], payload: &[u8]) -> Option<FishInput> {
        let held = |(_, held): &(i64, Held)| matches!(held, Held::Pole { item: began } if Some(*began) == item);
        if !self.held.iter().any(held) {
            return None;
        }
        if rpc[..] == *net_event::SET_AIM_DIRECTION.as_bytes() {
            return one_vector(payload).map(FishInput::Aim);
        }
        if rpc[..] != *net_event::SET_CLIENT_CASTING.as_bytes() {
            return None;
        }
        match build::payload_params(payload)?[..] {
            [Param::Uint(casting)] => Some(FishInput::Casting(casting != 0)),
            [Param::Int(casting)] => Some(FishInput::Casting(casting != 0)),
            _ => None,
        }
    }

    /// `SetAimDirectionAndFire (vec3f aim)` on the thrower or the charged throw, to the inbox as a
    /// throw from the container field 4 names: on its counter when that engine-run counter began
    /// this item; of another thrower whose client predicts it with counter 0, which draws alone
    /// ([`Answer::draws`]), since the client drew whatever trvd answers (FACT `FUN_1407a9b70`).
    /// Nothing for another, or one in another layout.
    fn throw_rpc(
        &self,
        context: &Context<'_>,
        item: Option<i64>,
        counter: Option<i64>,
        payload: &[u8],
    ) -> Answer {
        let params = build::payload_params(payload);
        let (Some([Param::Vec3f(direction)]), Some(item), Some(counter)) =
            (params.as_deref(), item, counter)
        else {
            return Answer::default();
        };
        // The engine throws for the item its begin held, which the take is of; a picker's use
        // throws what it plays, which the world host checks.
        let held = self.held(Some(counter));
        let engine = held == Some(&Held::Engine { item }) || held == Some(&Held::Picked);
        if !engine && !self.throws.contains(&item) {
            return Answer::default();
        }
        let throw = AbilityInput::Throw {
            // The id's eight bytes as they are.
            item: item as u64,
            counter: if engine { counter } else { 0 },
            direction: *direction,
            container: context.component.unwrap_or(0),
        };
        if engine {
            return Answer::for_inbox(throw);
        }
        Answer {
            draws: vec![throw],
            ..Answer::default()
        }
    }

    /// The block RPCs (`crate::world::build`): `SetPlacement` of an interaction that holds a block
    /// or an object places it, `DamageBlocks` and `ConfirmBlockDestruction` of one that holds the
    /// block tool or a class ability wear and take blocks away, `SetTarget` and `ClearTarget` get
    /// nothing. `None` for another RPC; one whose interaction or payload does not fit is dropped
    /// (logged at debug, without values).
    fn build_rpc(&mut self, rpc: &[u8], counter: Option<i64>, payload: &[u8]) -> Option<Answer> {
        let name = std::str::from_utf8(rpc).ok()?;
        let held = self.held(counter);
        let request = match name {
            net_event::SET_PLACEMENT => match held {
                Some(Held::Block(item)) => {
                    build::placement_line(payload).map(|(pos, to, rotation, value)| {
                        BuildRequest::Place {
                            pos,
                            item: item.clone(),
                            to: (to != pos).then_some(to),
                            tool: build::tool_bits(rotation, value),
                        }
                    })
                }
                Some(Held::Object(item)) => {
                    build::placement(payload).map(|(pos, orientation)| BuildRequest::PlaceObject {
                        pos,
                        item: item.clone(),
                        orientation,
                    })
                }
                Some(Held::Framework { item, name }) => {
                    build::framework_placement(payload).map(|(pos, rotation)| {
                        BuildRequest::Framework {
                            pos,
                            item: item.clone(),
                            rotation,
                            name: name.clone(),
                            blueprint: None,
                        }
                    })
                }
                _ => None,
            },
            net_event::DAMAGE_BLOCKS => match held {
                Some(Held::BlockTool | Held::Engine { .. } | Held::Picked) => {
                    build::damaged_blocks(payload)
                        .map(|positions| BuildRequest::Damage { positions })
                }
                _ => None,
            },
            net_event::CONFIRM_BLOCK_DESTRUCTION => match held {
                Some(Held::BlockTool | Held::Engine { .. } | Held::Picked) => {
                    build::target_block(payload).map(|pos| BuildRequest::Destroy { pos })
                }
                _ => None,
            },
            // trvd keeps no target, so neither the aim nor its drop changes anything.
            net_event::SET_TARGET | net_event::CLEAR_TARGET => return Some(Answer::default()),
            _ => return None,
        };
        let Some(request) = request else {
            self.rpc_outcome = Some(Outcome::Dropped("no_interaction"));
            debug!(
                rpc = name,
                "block RPC without a fitting interaction or payload; dropped"
            );
            return Some(Answer::default());
        };
        Some(Answer {
            builds: vec![request],
            ..Answer::default()
        })
    }

    /// Whether a shot at `now` counts: a class ability's interaction is open, and fewer than
    /// [`SHOTS_PER_SECOND`] came in the current second.
    fn take_shot(&mut self, now: Instant) -> bool {
        let open = self
            .open_ability
            .is_some_and(|(_, began)| now.saturating_duration_since(began) <= SHOT_WINDOW);
        if !open {
            return false;
        }
        let (taken, since) = &mut self.shots;
        if since.is_none_or(|since| now.saturating_duration_since(since) >= Duration::from_secs(1))
        {
            *taken = 0;
            *since = Some(now);
        }
        if *taken >= SHOTS_PER_SECOND {
            self.note("misuse", "shots_capped");
            return false;
        }
        *taken += 1;
        true
    }

    /// The prefab path of the class ability whose interaction is `counter`, if it is one of the
    /// last [`MAX_HELD`].
    fn ability_path(&self, counter: i64) -> Option<Bytes> {
        self.ability_paths
            .iter()
            .rev()
            .find(|(kept, _)| *kept == counter)
            .map(|(_, path)| path.clone())
    }

    /// The strikes that fell due by `now` ([`Actions::attacks`]), without their abilities.
    #[cfg(test)]
    pub(super) fn strikes(&mut self, now: Instant) -> Vec<Strike> {
        self.attacks(now)
            .into_iter()
            .map(|attack| attack.strike)
            .collect()
    }

    /// The attacks that fell due by `now`: swings of the basic attack held down and class
    /// abilities, each with the facing of the last `SetInput` and its ability.
    pub(super) fn attacks(&mut self, now: Instant) -> Vec<Attack> {
        let mut attacks = Vec::new();
        if let Some(mut swings) = self.swings.take() {
            let (ability, counter) = (self.ability_path(swings.counter), Some(swings.counter));
            let yaw = self.yaw;
            let swing = |timed| Attack {
                strike: Strike::Swing { yaw },
                ability: ability.clone(),
                counter,
                timed,
            };
            if matches!(swings.timing, Timing::Waiting) && now >= swings.first {
                // No answer by the first swing: the fixed cadence.
                swings.timing = Timing::Fixed;
            }
            let keep = match &mut swings.timing {
                Timing::Waiting => true,
                Timing::Fixed => {
                    while swings.next <= now && swings.next <= swings.until {
                        attacks.push(swing(None));
                        swings.next += SWING_PERIOD;
                    }
                    swings.next <= swings.until
                }
                Timing::Animated {
                    plan,
                    variant,
                    start,
                    hit,
                    key,
                } => {
                    let mut keep = true;
                    while attacks.len() < MAX_HITS_AT_ONCE {
                        let Some(planned) = plan.variants.get(*variant) else {
                            keep = false;
                            break;
                        };
                        let seconds = |at: f32| animation_time(at, planned.rate);
                        let (hits, next_at, after) =
                            (&planned.hits, planned.next_at, planned.after);
                        if let Some((at, name)) = planned.keys.get(*key)
                            && planned.next_event(*hit, *key) == Some(*at)
                        {
                            if *start + seconds(*at) > now {
                                break;
                            }
                            self.text_keys.push(name.clone());
                            *key += 1;
                            continue;
                        }
                        if let Some(&at) = hits.get(*hit) {
                            if *start + seconds(at) > now {
                                break;
                            }
                            attacks.push(swing(Some(SwingHit {
                                variant: *variant,
                                hit: *hit,
                                began: start.into_std(),
                                rate: planned.rate,
                            })));
                            *hit += 1;
                            continue;
                        }
                        let next = *start + seconds(next_at.max(MIN_SWING));
                        let last = swings
                            .ended
                            .map_or(swings.until, |end| end.min(swings.until));
                        if next > last {
                            keep = false;
                            break;
                        }
                        if next > now {
                            break;
                        }
                        (*start, *variant, *hit, *key) = (next, after, 0, 0);
                    }
                    keep
                }
            };
            if keep {
                self.swings = Some(swings);
            } else if swings.ended.is_none() {
                // Held past MAX_HOLD with no end from the client.
                self.note("desync", "swing_held_out");
            }
        }
        let mut waiting = std::mem::take(&mut self.ability_strikes);
        waiting.retain_mut(|strike| {
            let ability = self.ability_path(strike.counter);
            let (timed, keep) = strike.due(now);
            let counter = Some(strike.counter);
            attacks.extend(timed.into_iter().map(|timed| Attack {
                strike: Strike::Ability,
                ability: ability.clone(),
                counter,
                timed,
            }));
            keep
        });
        self.ability_strikes = waiting;
        attacks
    }

    /// The world host's answer for the held attack `counter`: its swings timed by `plan`, or
    /// by the fixed cadence without one.
    pub(super) fn set_plan(&mut self, counter: i64, plan: Option<SwingPlan>) {
        if let Some(strike) = self
            .ability_strikes
            .iter_mut()
            .find(|strike| strike.counter == counter)
        {
            if matches!(strike.timing, Timing::Waiting) {
                // A swing without a hit of its own strikes at the fixed time.
                let hits = plan.as_ref().is_some_and(|plan| {
                    plan.variants
                        .get(plan.start)
                        .is_some_and(|swing| !swing.hits.is_empty())
                });
                strike.timing = Timing::of(plan.filter(|_| hits), strike.began);
            }
            return;
        }
        let Some(swings) = self.swings.as_mut() else {
            return;
        };
        if swings.counter != counter || !matches!(swings.timing, Timing::Waiting) {
            return;
        }
        swings.timing = Timing::of(plan, swings.began);
    }

    /// Keeps `due` for `at`; `false` when [`MAX_TIMERS`] are waiting.
    fn schedule(&mut self, at: Instant, due: Due) -> bool {
        if self.timers.len() >= MAX_TIMERS {
            debug!("too many answers waiting on this connection; one is not scheduled");
            self.note("misuse", "timers_full");
            return false;
        }
        self.timers.push(Timer { at, due });
        true
    }

    /// Whether a recall's channel ended outside a hub since the last call: the game connection
    /// then changes the player's world to the hub (`crate::travel`).
    pub(super) fn take_recall(&mut self) -> bool {
        std::mem::take(&mut self.recall)
    }

    /// The tombstone a revive's full channel was held on since the last call: the game connection
    /// has the world host raise its player (`libretrv_world`'s `revive`).
    pub(super) fn take_revive(&mut self) -> Option<i64> {
        self.revive.take()
    }

    /// How long the revive's channel runs: its 0x182's length in `prefabs`, else
    /// [`REVIVE_CHANNEL`].
    fn revive_channel(prefabs: &Prefabs) -> Duration {
        let reviver = prefabs.get(libretrv_world::REVIVER);
        let channel = reviver.and_then(|reviver| reviver.revive_channel);
        channel
            .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok())
            .unwrap_or(REVIVE_CHANNEL)
    }

    /// The revive's channel of the interaction `counter` ends at `now`: done when its channel is
    /// over within [`REVIVE_SLACK`], its timer then due at once, so that the game loop's next
    /// drain takes it ([`Actions::due`], [`Actions::take_revive`]); else called off.
    fn end_revive(&mut self, counter: i64, now: Instant) {
        let timer = (self.timers.iter_mut())
            .find(|timer| matches!(timer.due, Due::Revive { counter: of } if of == counter));
        let Some(timer) = timer else { return };
        if timer.at <= now + REVIVE_SLACK {
            timer.at = timer.at.min(now);
        } else {
            self.drop_revive();
        }
    }

    /// The revive under way, and its channel's timer, called off.
    fn drop_revive(&mut self) {
        self.reviving = None;
        (self.timers).retain(|timer| !matches!(timer.due, Due::Revive { .. }));
    }

    /// An RPC of the reviver's 0x182 ([`REVIVER_COMPONENT`]) of the interaction `counter`:
    /// `SetTarget (int64)` names its tombstone, `Cancel` calls it off (FACT `FUN_140736a20`,
    /// `FUN_140736aa0`).
    fn reviver_rpc(&mut self, rpc: &[u8], counter: Option<i64>, payload: &[u8]) {
        let Some((of, target)) = self.reviving.as_mut() else {
            return;
        };
        if counter.is_some_and(|counter| counter != *of) {
            return;
        }
        if rpc[..] == *net_event::CANCEL.as_bytes() {
            self.drop_revive();
        } else if rpc[..] == *net_event::SET_TARGET.as_bytes() {
            let params = build::payload_params(payload);
            *target = params
                .and_then(|params| params.first()?.as_i64())
                .or(*target);
        }
    }

    /// Where the hub's recall sent the player by `TeleportTo` since the last call: the game
    /// connection has the world host send the columns there at once.
    pub(super) fn take_teleported(&mut self) -> Option<[f32; 3]> {
        self.teleported.take()
    }

    /// When the next answer or strike is due, if any.
    pub(super) fn next_due(&self) -> Option<Instant> {
        let sync = self.sync.map(|(at, _)| at);
        let swing = self.swings.as_ref().map(Swings::due);
        self.timers
            .iter()
            .map(|timer| timer.at)
            .chain(sync)
            .chain(swing)
            .chain(self.ability_strikes.iter().map(AbilityStrike::next))
            .min()
    }

    /// The player's frames due by `context.now`, in the order they fell due.
    pub(super) fn due(&mut self, context: &Context<'_>) -> Vec<Vec<RawMessage>> {
        let now = context.now;
        self.timers.sort_by_key(|timer| timer.at);
        let ready = self
            .timers
            .iter()
            .take_while(|timer| timer.at <= now)
            .count();
        let mut frames: Vec<Vec<RawMessage>> = self
            .timers
            .drain(..ready)
            .filter_map(|timer| match timer.due {
                Due::Cooldown(path) => Some(vec![protocol::cooldown_complete(
                    context.entity,
                    path,
                    "",
                    "",
                )]),
                Due::Teleport { to, .. } => {
                    self.teleported = Some(to);
                    Some(vec![protocol::teleport_to(context.entity, to)])
                }
                Due::Recall { .. } => {
                    self.recall = true;
                    None
                }
                Due::Revive { counter } => {
                    // Its channel ran: its target, once named, is taken.
                    let reviving = self.reviving.take_if(|(of, _)| *of == counter);
                    self.revive = reviving.and_then(|(_, target)| target).or(self.revive);
                    None
                }
            })
            .collect();
        if let Some((at, period)) = self.sync
            && at <= now
        {
            frames.push(vec![protocol::world_time_sync(context.clock.now())]);
            let mut next = at + period;
            while next <= now && !period.is_zero() {
                next += period;
            }
            self.sync = Some((next, period));
        }
        frames
    }

    /// Carries out `answer`, to an event of `session`'s player arrived at `at`: asks the world
    /// host how a held attack's swings fall ([`Actions::set_plan`]), then puts the draws and inputs
    /// in its `inbox` and posts the relays, strikes, builds, respawn, click-offs, world
    /// interaction, key's end, weapon's hide mask, after the ride's change of the bar, then a ring
    /// box's use. The player's own frames come back.
    pub(super) async fn carry_out(
        &mut self,
        shared: &Shared,
        host: &WorldHandle,
        session: SessionId,
        inbox: Option<&Inbox>,
        answer: Answer,
        at: Instant,
    ) -> Vec<Vec<RawMessage>> {
        let Answer {
            mut own,
            mut others,
            strikes,
            mut builds,
            facing,
            respawn,
            click_off,
            weapon_hidden,
            riding,
            interactive,
            key_end,
            used,
            swing_begin,
            picker_begin,
            inputs,
            draws,
            ride_blocked,
            teleported,
            geode,
        } = answer;
        if let Some((counter, path)) = swing_begin {
            // The world host knows the ability's swings and the player's attack speed
            // (SwingPlan); until it answers, nothing swings.
            let now = at.into_std();
            let plan = host
                .call_world(move |_, world| world.swing_plan(session, &path, now))
                .await
                .ok()
                .flatten();
            self.set_plan(counter, plan);
        }
        if let Some((counter, item, path)) = picker_begin {
            // Whether it swings hangs on the weapon, which the world host knows.
            let now = at.into_std();
            let picked = host
                .call_world(move |_, world| world.picked_swings(session, item, &path, now))
                .await
                .ok()
                .flatten();
            if let Some(picked) = picked {
                self.swing_picked(counter, picked, at);
            }
        }
        if let Some(riding) = riding {
            // The world host keeps the ride for the launcher's begins; a change of the bar it
            // makes comes back as updates that go with the conveyance's.
            let bar = host
                .call_world(move |store, world| world.ride(store, session, riding))
                .await
                .ok()
                .flatten();
            if let Some(bar) = bar {
                ride_frames(&mut own, &mut others, riding, bar);
            }
        }
        if let Some(mounted) = ride_blocked {
            let _ = host
                .call_world(move |store, world| world.ride_while_blocked(store, session, mounted))
                .await;
        }
        if let Some(inbox) = inbox {
            // A draw takes no slot of the bound, which the strikes need.
            for draw in draws {
                if !inbox.push(draw, at.into_std()) {
                    trace!("the ability inbox is full; a draw dropped");
                }
            }
            self.post_inputs(host, session, inbox, inputs, at);
        }
        self.post(shared, host, session, others, facing);
        self.post_strikes(shared, host, session, strikes);
        // A framework's blueprint is read off the runtime before the world host builds it.
        for request in &mut builds {
            if let BuildRequest::Framework {
                name, blueprint, ..
            } = request
            {
                let read = super::stamp::load_framework(shared.blueprints.clone(), name.clone());
                *blueprint = read.await;
            }
        }
        self.post_builds(shared, host, session, builds);
        if respawn {
            self.post_respawn(shared, host, session);
        }
        for effect in click_off {
            self.post_click_off(shared, host, session, effect);
        }
        if let Some(interaction) = interactive {
            self.post_interactive(shared, host, session, interaction);
        }
        if teleported {
            post_bounded!(self, host, shared, "a teleport's end", |_, world| {
                world.delve_teleport_finished(session);
            });
        }
        for ask in geode {
            post_bounded!(self, host, shared, "a cave's ask", |_, world| {
                world.geode_ask(session, ask);
            });
        }
        if let Some(counter) = key_end {
            self.post_key_end(shared, host, session, counter);
        }
        if let Some((item, counter)) = used {
            // An answer that takes the item the client's tooltip shows waits, as the game
            // connection's do (docs/research/client-crashes.md section 8).
            tokio::time::sleep(super::EQUIP_ANSWER_DELAY).await;
            let used =
                host.call_world(move |store, world| world.use_box(store, session, item, counter));
            if let Err(gone) = used.await {
                debug!(%gone, "the world host is gone; a consumable's use dropped");
            }
        }
        if let Some(mask) = weapon_hidden {
            self.post_weapon_hidden(shared, host, session, mask);
        }
        own
    }

    /// Hands `relays` to the world host for the others in range of `session`'s player, and a new
    /// `facing` to keep (module docs).
    pub(super) fn post(
        &mut self,
        shared: &Shared,
        host: &WorldHandle,
        session: SessionId,
        relays: Vec<Relay>,
        facing: Option<f32>,
    ) {
        if relays.is_empty() && facing.is_none() {
            return;
        }
        let Some(slot) = RelaySlot::take(&self.in_flight) else {
            // A dropped facing goes again with the next `SetInput`.
            if facing.is_some() {
                self.kept_yaw = None;
            }
            self.drop_relay(shared);
            return;
        };
        let posted = host.post_world(move |_, world| {
            let _slot = slot;
            if let Some(yaw) = facing {
                world.face(session, yaw);
            }
            world.relay(session, relays);
        });
        if !posted {
            trace!("the world host is gone; relay dropped");
        }
    }

    /// Hands `strikes` to the world host for `session`'s player (module docs), under the same
    /// bound as the relays; an engine-run melee's strike of a use the engine does not run hits
    /// nothing ([`super::host::WorldHost::unrun_melee`]).
    pub(super) fn post_strikes(
        &mut self,
        shared: &Shared,
        host: &WorldHandle,
        session: SessionId,
        strikes: Vec<Attack>,
    ) {
        let keys = std::mem::take(&mut self.text_keys);
        if strikes.is_empty() && keys.is_empty() {
            return;
        }
        let yaw = self.yaw;
        post_bounded!(self, host, shared, "strike", |store, world| {
            let now = std::time::Instant::now();
            for key in keys {
                world.text_key(store, session, &key, now);
            }
            for Attack {
                strike,
                ability,
                counter,
                timed,
            } in strikes
            {
                if world.unrun_melee(session, ability.as_deref(), counter) {
                    continue;
                }
                let strike = world.melee_of(session, strike, ability.as_deref(), yaw, now, timed);
                world.strike(store, session, strike.clone(), ability.as_deref(), now);
                world.attack_blocks(session, strike, ability.as_deref(), now);
            }
        });
    }

    /// Puts `inputs`, arrived at `at`, in `session`'s player's `inbox`, then posts the world host
    /// a drain of it under the same bound as the relays ([`super::host::WorldHost::drain_inbox`]).
    /// A drain the bound drops loses nothing: the next one, or the world's tick, takes the inputs
    /// in order ([`super::inbox`]).
    pub(super) fn post_inputs(
        &mut self,
        host: &WorldHandle,
        session: SessionId,
        inbox: &Inbox,
        inputs: Vec<AbilityInput>,
        at: Instant,
    ) {
        if inputs.is_empty() {
            return;
        }
        for input in inputs {
            if !inbox.push(input, at.into_std()) {
                trace!("the ability inbox is full; an input dropped");
            }
        }
        post_bounded!(
            self,
            host,
            busy "the world is busy; the inbox waits for the next drain",
            "an inbox drain",
            |store, world| {
                world.drain_inbox(store, session);
            }
        );
    }

    /// Tells the world host the hide mask of `session`'s player's weapon slot
    /// ([`super::host::WorldHost::hide_weapon`]), under the same bound as the relays.
    pub(super) fn post_weapon_hidden(
        &mut self,
        shared: &Shared,
        host: &WorldHandle,
        session: SessionId,
        mask: i64,
    ) {
        post_bounded!(self, host, shared, "the weapon's hide mask", |_, world| {
            world.hide_weapon(session, mask);
        });
    }

    /// Hands an interaction with a world entity to the world host
    /// ([`super::host::WorldHost::world_interaction`]), under the same bound as the relays.
    pub(super) fn post_interactive(
        &mut self,
        shared: &Shared,
        host: &WorldHandle,
        session: SessionId,
        (subject, counter): (i64, i64),
    ) {
        post_bounded!(self, host, shared, "an interaction", |store, world| {
            world.world_interaction(store, session, subject, counter);
        });
    }

    /// Hands the end of a key's use to the world host ([`super::host::WorldHost::end_key`]), under
    /// the same bound as the relays.
    pub(super) fn post_key_end(
        &mut self,
        shared: &Shared,
        host: &WorldHandle,
        session: SessionId,
        counter: i64,
    ) {
        post_bounded!(self, host, shared, "a key's end", |store, world| {
            world.end_key(store, session, counter);
        });
    }

    /// Asks the world host to respawn `session`'s dead player ([`super::host::WorldHost::respawn`]),
    /// under the same bound as the relays.
    pub(super) fn post_respawn(&mut self, shared: &Shared, host: &WorldHandle, session: SessionId) {
        post_bounded!(self, host, shared, "respawn request", |_, world| {
            world.respawn(session);
        });
    }

    /// Asks the world host to end `session`'s player's effect `effect`
    /// ([`super::host::WorldHost::click_off`]), under the same bound as the relays.
    fn post_click_off(
        &mut self,
        shared: &Shared,
        host: &WorldHandle,
        session: SessionId,
        effect: i64,
    ) {
        post_bounded!(self, host, shared, "a click-off", |store, world| {
            world.click_off(store, session, effect);
        });
    }

    /// Hands `builds` to the world host for `session`'s player
    /// ([`super::host::WorldHost::build`]), under the same bound as the relays.
    pub(super) fn post_builds(
        &mut self,
        shared: &Shared,
        host: &WorldHandle,
        session: SessionId,
        builds: Vec<BuildRequest>,
    ) {
        if builds.is_empty() {
            return;
        }
        post_bounded!(self, host, shared, "build request", |store, world| {
            let now = std::time::Instant::now();
            for request in builds {
                world.build(store, session, request, now);
            }
        });
    }

    /// Hands a map column the client lacks to the world host for `session`'s player
    /// ([`super::host::WorldHost::column_requested`]), under the same bound as the relays; past
    /// it the request is dropped uncounted, since the client asks again while the column is
    /// missing.
    pub(super) fn post_column_request(
        &mut self,
        host: &WorldHandle,
        session: SessionId,
        origin: [i32; 2],
    ) {
        post_bounded!(
            self,
            host,
            busy "the world is busy; column request dropped",
            "column request",
            |_, world| {
                world.column_requested(session, origin);
            }
        );
    }

    /// How the last item RPC was met, when it was not served or was dropped (`crate::telemetry`);
    /// taken once.
    pub(super) fn take_rpc_outcome(&mut self) -> Option<Outcome> {
        self.rpc_outcome.take()
    }

    /// Counts one of `class`/`key` for the telemetry.
    fn note(&mut self, class: &'static str, key: &'static str) {
        match self
            .noted
            .iter_mut()
            .find(|(c, k, _)| (*c, *k) == (class, key))
        {
            Some((.., n)) => *n += 1,
            None => self.noted.push((class, key, 1)),
        }
    }

    /// The caps and desyncs met since the last call (`crate::telemetry`).
    pub(super) fn take_noted(&mut self) -> Vec<(&'static str, &'static str, u64)> {
        std::mem::take(&mut self.noted)
    }

    /// Relays dropped because [`RELAYS_IN_FLIGHT`] were waiting.
    pub(super) fn dropped_relays(&self) -> u64 {
        self.dropped_relays
    }

    /// Counts a relay dropped because [`RELAYS_IN_FLIGHT`] were waiting, here and for
    /// `server.metrics`.
    fn drop_relay(&mut self, shared: &Shared) {
        self.dropped_relays += 1;
        shared
            .counted
            .relays_dropped
            .fetch_add(1, Ordering::Relaxed);
    }
}

/// Puts a ride's change of the bar ([`super::host::WorldHost::ride`]), `mine` and `theirs`, among
/// `own` and `others`, whose last are the conveyance's updates: in their place when `riding` joins
/// them; else before them on foot, where the change can only take the launcher off (OBSERVED: the
/// official dismount's update emptied the slot ahead of 0xA2), and after them otherwise.
fn ride_frames(
    own: &mut Vec<Vec<RawMessage>>,
    others: &mut Vec<Relay>,
    riding: Riding,
    [mine, theirs]: [RawMessage; 2],
) {
    if riding.joins
        && let (Some(frame), Some((relay, _))) = (own.last_mut(), others.last_mut())
    {
        (*frame, *relay) = (vec![mine], vec![theirs]);
        return;
    }
    let ahead = usize::from(riding.slot.is_none());
    own.insert(own.len().saturating_sub(ahead), vec![mine]);
    others.insert(
        others.len().saturating_sub(ahead),
        (vec![theirs], Delivery::Reliable),
    );
}

/// Whether the item `item` moves as a conveyance kind of `barred`, a bit each: one holding 0xA0
/// whose s1 f5 names such a kind (FACT `FUN_140771060` reads it).
pub(crate) fn rides_barred(item: &ItemDef, barred: u8) -> bool {
    item.has(MOUNT_DATA_COMPONENT) && item.conveyance_kinds.iter().any(|&kind| bars(barred, kind))
}

/// Whether the conveyance kinds `barred`, a bit each, hold `kind` (on foot none does).
fn bars(barred: u8, kind: i64) -> bool {
    u32::try_from(kind).is_ok_and(|kind| kind < 8 && barred & (1 << kind) != 0)
}

/// Whether `SetClientMounted (state, slot)` mounts a kind of `barred`.
fn mounts_barred(params: &[Param], barred: u8) -> bool {
    let [state, slot, ..] = params else {
        return false;
    };
    let (Some(state), Some(slot)) = (state.as_i64(), slot.as_i64()) else {
        return false;
    };
    state != 0 && protocol::conveyance_kind(slot).is_some_and(|kind| bars(barred, kind))
}

/// Whether a `SetClientMounted (state, slot)` mounts (any state but 0).
fn mounted(params: &[Param]) -> Option<bool> {
    Some(params.first()?.as_i64()? != 0)
}

/// The one vector an item RPC's payload is, `(vec3f)`: a blink's direction; `None` for another
/// layout (as [`two_vectors`]).
fn one_vector(payload: &[u8]) -> Option<[f32; 3]> {
    match build::payload_params(payload)?[..] {
        [Param::Vec3f(only)] => Some(only),
        _ => None,
    }
}

/// The two vectors an item RPC's payload leads with, `(vec3f, vec3f, ..)`: a shot's origin and
/// direction, an aim's direction and target; `None` for another layout. The payload is parameters
/// of its own, then one 0x00 (s7-net-events section 3.1).
fn two_vectors(payload: &[u8]) -> Option<([f32; 3], [f32; 3])> {
    match build::payload_params(payload)?[..] {
        [Param::Vec3f(first), Param::Vec3f(second), ..] => Some((first, second)),
        _ => None,
    }
}

/// Whether the class ability `path` is a basic attack (`.../basic_attack...`,
/// `basic_melee_delegate`, ...; s8-combat section 8.1).
fn is_basic_attack(path: &[u8]) -> bool {
    path.windows(b"basic_".len())
        .any(|window| window == b"basic_")
}

/// Whether `picker`'s pick of the 0x6C `played` swings while held, as a basic attack's: its picker
/// is the basic attack (slot type 17, FACT `BasicAbility`) or `played` is a `basic_` item. Any
/// other pick strikes once, as a bare one does.
pub(crate) fn picked_held(picker: &AbilityUse, played: &AbilityUse) -> bool {
    picker.slot_type == Some(slot_type::BASIC_ABILITY) || is_basic_attack(played.path.as_bytes())
}

/// One of a connection's [`RELAYS_IN_FLIGHT`], held until its relay ran.
struct RelaySlot(Arc<AtomicUsize>);

impl RelaySlot {
    fn take(in_flight: &Arc<AtomicUsize>) -> Option<Self> {
        if in_flight.fetch_add(1, Ordering::AcqRel) >= RELAYS_IN_FLIGHT {
            in_flight.fetch_sub(1, Ordering::AcqRel);
            return None;
        }
        Some(Self(Arc::clone(in_flight)))
    }
}

impl Drop for RelaySlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// A cave's `SetMode` to its owner (`host::geode::explorer`); not routed elsewhere.
fn geode_set_mode(context: &Context<'_>, params: &[Param]) -> Route<Answer> {
    if context.kind != WorldKind::GeodeCave {
        return Route::NotHandled;
    }
    geode::explorer::set_mode(context, params)
}

/// A cave's `BeginJumpWithId` or `EndJumpWithId` (`name`) to its owner
/// (`host::geode::ncharge`), added to the relay: `None` when it does not serve it.
fn geode_jump(context: &Context<'_>, name: &str, params: &[Param]) -> Option<Answer> {
    if context.kind != WorldKind::GeodeCave {
        return None;
    }
    let routed = if name == net_event::BEGIN_JUMP_WITH_ID {
        geode::ncharge::jump_begin(context, params)
    } else {
        geode::ncharge::jump_end(context, params)
    };
    match routed {
        Route::Handled(answer) => Some(answer),
        Route::NotHandled => None,
    }
}

#[cfg(test)]
mod tests {
    use libretrv_codec::generated::exe_103_457 as wire;
    use libretrv_codec::typed::Message;

    use super::*;
    use crate::reading;

    /// A three-byte entity id, as the real client's, for the official sizes.
    const ENTITY: u64 = 70_000;

    /// Where the hub's recall sends the player.
    const HOME: [f32; 3] = [63.5, 85.0, 64.5];

    fn hex(bytes: &[u8]) -> String {
        bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// `(actor, name, field 4, params bytes)` of a server net event, the actor checked to travel
    /// as a wire-3 varint.
    fn event(message: &RawMessage) -> (u64, String, Option<u32>, Vec<u8>) {
        assert_eq!(message.field(0).unwrap().wire, 3, "the actor as wire 3");
        let event = wire::WorldNetEvent::from_raw(message).unwrap();
        (
            event.entity_id,
            event.event_name,
            event.event_constant,
            event.params.bytes.to_vec(),
        )
    }

    /// Kind-6 parameters, `0c <f64>` each.
    fn f64s(values: &[f64]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| {
                let mut tagged = vec![0x0c];
                tagged.extend(value.to_le_bytes());
                tagged
            })
            .collect()
    }

    fn text(value: &'static str) -> Param {
        Param::text(value)
    }

    fn own(message: RawMessage) -> Vec<Vec<RawMessage>> {
        vec![vec![message]]
    }

    #[test]
    fn the_ping_answer_and_the_time_sync_have_the_official_forms() {
        // s7-net-events section 5.1: {0: own, 1: 0c <t_client> 0c <t_server>, 2: "Ping", 4: 84},
        // 41 B.
        let ping = protocol::ping_answer(ENTITY, 12.5, 100.25);
        assert_eq!(ping.encoded_len(), 41);
        assert_eq!(
            event(&ping),
            (ENTITY, "Ping".to_owned(), Some(84), f64s(&[12.5, 100.25]))
        );
        // Section 5.2: {0: 12, 1: 0c <seconds>, 2: "ReceiveWorldTimeSynchronization", 4: 359},
        // 58 B.
        let sync = protocol::world_time_sync(2640.03);
        assert_eq!(sync.encoded_len(), 58);
        assert_eq!(
            event(&sync),
            (
                12,
                "ReceiveWorldTimeSynchronization".to_owned(),
                Some(359),
                f64s(&[2640.03])
            )
        );
    }

    #[test]
    fn the_conveyance_and_hide_mask_components_are_the_official_bytes() {
        // s7-net-events sections 8 and 15 item 1: 0xA2 `[10 <zz slot>] 20 <zz kind> 1e`.
        let a2 = |kind, slot| hex(&protocol::conveyance_component(kind, slot));
        assert_eq!(a2(0, None), "a2 01 03 20 00 1e", "mount, own");
        assert_eq!(a2(0, Some(12)), "a2 01 05 10 18 20 00 1e", "mount, others");
        assert_eq!(a2(1, Some(22)), "a2 01 05 10 2c 20 02 1e", "magrider");
        assert_eq!(a2(2, Some(13)), "a2 01 05 10 1a 20 04 1e", "wings");
        assert_eq!(a2(-1, None), "a2 01 03 20 01 1e", "on foot");
        // 0x84 `be 02 d0 06 04 <zz mask> 08 1e`: 1 conveyance, 8 build mode, 9 both.
        let mask = |mask| hex(&protocol::hide_mask_component(mask));
        assert_eq!(mask(1), "84 01 08 be 02 d0 06 04 02 08 1e");
        assert_eq!(mask(8), "84 01 08 be 02 d0 06 04 10 08 1e");
        assert_eq!(mask(9), "84 01 08 be 02 d0 06 04 12 08 1e");
        assert_eq!(mask(0), "84 01 08 be 02 d0 06 04 00 08 1e");

        // The update carries 0xA2, then 0x84, and reads back.
        let update = protocol::conveyance_update(ENTITY, 0, Some(12), 1);
        assert_eq!(update.type_id, wire::WorldEntityUpdate::TYPE_ID);
        assert_eq!(update.field(0).unwrap().wire, 3);
        assert_eq!(
            hex(update.field(1).unwrap().value.as_bytes().unwrap()),
            "a2 01 05 10 18 20 00 1e 84 01 08 be 02 d0 06 04 02 08 1e"
        );
        let round = RawMessage::parse(update.encode().unwrap()).unwrap();
        assert_eq!(
            reading::parse_action_update(&round),
            Some(reading::ActionUpdate {
                entity: ENTITY,
                conveyance: Some((0, Some(12))),
                hide_mask: Some(1),
            })
        );
        assert_eq!(
            reading::parse_action_update(&protocol::hide_mask_update(5, 9)),
            Some(reading::ActionUpdate {
                entity: 5,
                conveyance: None,
                hide_mask: Some(9),
            })
        );
        // Anything else is not read as one.
        let refused = [
            protocol::transform_update(5, [0.0; 3], None, None),
            protocol::build_mode_update(5, 1),
            protocol::ping_answer(5, 1.0, 2.0),
        ];
        for message in &refused {
            assert_eq!(reading::parse_action_update(message), None);
        }
        let odd = |components: &[u8]| RawMessage {
            type_id: wire::WorldEntityUpdate::TYPE_ID,
            fields: vec![
                libretrv_codec::RawField::uint(0, 5),
                libretrv_codec::RawField::bytes(1, components.to_vec()),
            ],
        };
        for bytes in [
            &[0xa2, 0x01, 0x03, 0x30, 0x00, 0x1e][..],
            &[0xa2, 0x01, 0x02, 0x20, 0x00],
            &[0x84, 0x01, 0x05, 0xbe, 0x02, 0xd0, 0x06, 0x04],
            &[0xa2, 0x01, 0x03, 0x20, 0x00, 0x1e, 0xff],
        ] {
            assert_eq!(reading::parse_action_update(&odd(bytes)), None, "{bytes:?}");
        }
    }

    #[test]
    fn the_relayed_events_have_the_official_forms() {
        // s7-net-events sections 6, 7 and 15: the sizes with a three-byte id, field 4 left out
        // for the events on the entity itself.
        let mut counter = vec![0x06];
        counter.extend(9i64.to_le_bytes());
        let cancel = protocol::cancel_interaction(ENTITY, 9);
        assert_eq!(cancel.encoded_len(), 46);
        assert!(cancel.field(4).is_none());
        assert_eq!(
            event(&cancel),
            (
                ENTITY,
                "CancelInteractionRPC".to_owned(),
                None,
                counter.clone()
            )
        );
        let begin = protocol::begin_interaction(ENTITY, 9);
        assert_eq!(begin.encoded_len(), 42);
        assert_eq!(
            event(&begin),
            (ENTITY, "BeginInteraction".to_owned(), None, counter.clone())
        );
        let end = protocol::end_interaction(ENTITY);
        assert_eq!(end.encoded_len(), 31);
        assert_eq!(
            event(&end),
            (ENTITY, "EndInteraction".to_owned(), None, Vec::new())
        );

        let jump = protocol::jump_begin_relay(ENTITY, 9);
        let sizes: Vec<usize> = jump.iter().map(RawMessage::encoded_len).collect();
        assert_eq!(sizes, [40, 41]);
        assert_eq!(
            event(&jump[0]),
            (
                ENTITY,
                "DisableWingsMovement".to_owned(),
                Some(294),
                Vec::new()
            )
        );
        assert_eq!(
            event(&jump[1]),
            (ENTITY, "BeginJumpWithId".to_owned(), None, counter.clone())
        );
        let ended = protocol::jump_end_relay(ENTITY, 9);
        assert_eq!(ended.encoded_len(), 39);
        assert_eq!(
            event(&ended),
            (ENTITY, "EndJumpWithId".to_owned(), None, counter)
        );
        let glide = protocol::wings_movement(ENTITY, true);
        assert_eq!(glide.encoded_len(), 39);
        assert_eq!(
            event(&glide),
            (
                ENTITY,
                "EnableWingsMovement".to_owned(),
                Some(294),
                Vec::new()
            )
        );

        // TeleportTo: `0e <x y z> 0a 00000000`, 45 B, no field 4 (section 7.3).
        let teleport = protocol::teleport_to(ENTITY, HOME);
        assert_eq!(teleport.encoded_len(), 45);
        let mut position = vec![0x0e];
        for value in HOME {
            position.extend(value.to_le_bytes());
        }
        position.extend([0x0a, 0, 0, 0, 0]);
        assert_eq!(
            event(&teleport),
            (ENTITY, "TeleportTo".to_owned(), None, position)
        );

        // CooldownComplete: `08 <len> <path> 08 00 08 00`, field 4 = 137 (section 15 item 1).
        let path = Bytes::from_static(b"collections/mount/x");
        let (actor, name, component, params) =
            event(&protocol::cooldown_complete(ENTITY, path, "", ""));
        assert_eq!(
            (actor, name.as_str(), component),
            (ENTITY, "CooldownComplete", Some(137))
        );
        let mut expected = vec![0x08, 19];
        expected.extend(b"collections/mount/x");
        expected.extend([0x08, 0x00, 0x08, 0x00]);
        assert_eq!(params, expected);
    }

    #[test]
    fn the_facing_travels_as_a_quaternion_about_y() {
        // s7-net-events section 5.3: x and z are 0, and 2·atan2(qy, qw) is the yaw.
        for yaw in [0.0f32, 1.0, -2.5, std::f32::consts::PI, 21.01] {
            let [x, y, z, w] = protocol::yaw_quaternion(yaw);
            assert_eq!((x, z), (0.0, 0.0));
            assert!((y * y + w * w - 1.0).abs() < 1e-6, "a unit quaternion");
            let turn = std::f32::consts::TAU;
            let diff = (2.0 * y.atan2(w) - yaw).rem_euclid(turn);
            assert!(diff < 1e-4 || turn - diff < 1e-4, "{yaw}");
        }
        let (actor, name, component, params) = event(&protocol::rotation_local(ENTITY, 1.0));
        assert_eq!(
            (actor, name.as_str(), component),
            (ENTITY, "SetRotationLocal", Some(23))
        );
        assert_eq!(params[0], 0x12, "kind 9");
        assert_eq!(
            net_event::parse_params(&params).unwrap(),
            [Param::Quat(protocol::yaw_quaternion(1.0))]
        );
    }

    /// The one held item of the fixture's catalog that places an object.
    const STATION_ITEM: &str = "placeable/crafting/workbench";

    /// The one ability of the fixture's that the engine runs.
    const ENGINE_ABILITY: &str = "abilities/test/engine_shards";

    /// The one key of the fixture's that a vault's lock takes.
    const KEY_ITEM: &str = "item/key/zq_key";

    /// One connection's actions in the hub, with its world's clock and a clock of its own.
    struct Fixture {
        actions: Actions,
        clock: WorldClock,
        now: Instant,
        objects: ObjectCatalog,
        keys: Vec<String>,
        engine: EngineAbilities,
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                actions: Actions::default(),
                clock: WorldClock::new(std::time::Instant::now()),
                now: Instant::now(),
                objects: ObjectCatalog::from_pairs([(
                    STATION_ITEM.to_owned(),
                    format!("{STATION_ITEM}_interactive"),
                )]),
                keys: vec![KEY_ITEM.to_owned()],
                engine: EngineAbilities::from_paths([(ENGINE_ABILITY, ShotHit::Full)])
                    .with_conveyances(["collections/mount/x", "collections/wings/x"]),
            }
        }

        /// The event in a world whose recall goes `home`.
        fn on_in(
            &mut self,
            home: Option<[f32; 3]>,
            name: &str,
            params: &[Param],
        ) -> Option<Answer> {
            let context = Context {
                entity: ENTITY,
                clock: &self.clock,
                home,
                now: self.now,
                objects: &self.objects,
                blocks: &BlockCatalog::default(),
                keys: &self.keys,
                items: &ItemCatalog::default(),
                prefabs: &Prefabs::default(),
                lootboxes: &LootboxBook::default(),
                recipes: &RecipeBook::default(),
                loot_tags: LootTags::builtin(),
                engine: &self.engine,
                component: None,
                catalog: None,
                kind: WorldKind::Hub,
            };
            self.actions.on_event(&context, name, params)
        }

        /// The event in the hub.
        fn on(&mut self, name: &str, params: &[Param]) -> Option<Answer> {
            self.on_in(Some(HOME), name, params)
        }

        fn due(&mut self) -> Vec<Vec<RawMessage>> {
            let context = Context {
                entity: ENTITY,
                clock: &self.clock,
                home: Some(HOME),
                now: self.now,
                objects: &self.objects,
                blocks: &BlockCatalog::default(),
                keys: &self.keys,
                items: &ItemCatalog::default(),
                prefabs: &Prefabs::default(),
                lootboxes: &LootboxBook::default(),
                recipes: &RecipeBook::default(),
                loot_tags: LootTags::builtin(),
                engine: &self.engine,
                component: None,
                catalog: None,
                kind: WorldKind::Hub,
            };
            self.actions.due(&context)
        }

        fn later(&mut self, millis: u64) {
            self.now += Duration::from_millis(millis);
        }
    }

    fn mount(state: u64, slot: i64) -> Vec<Param> {
        vec![Param::Uint(state), Param::Int(slot)]
    }

    /// The engine hears a glide from foot as the wings' and one off a mount as the mount's.
    #[test]
    fn the_engine_hears_a_glide_from_foot_as_the_wings_and_one_off_a_mount_as_the_mount() {
        let mut f = Fixture::new();
        let mut rode =
            |event, params: &[Param]| f.on(event, params).unwrap().riding.map(|r| r.ride());
        let ride = |slot, kind, mounted| {
            Some(EngineRide {
                slot: Some(slot),
                kind: Some(kind),
                mounted,
            })
        };
        let (glide, land, mounts) = (
            net_event::ENABLE_WINGS_MOVEMENT,
            net_event::DISABLE_WINGS_MOVEMENT,
            net_event::SET_CLIENT_MOUNTED,
        );
        assert_eq!(rode(mounts, &mount(2, 13)), ride(13, 2, true));
        assert_eq!(rode(glide, &[]), None);
        assert_eq!(rode(mounts, &mount(0, 13)), Some(EngineRide::FOOT));
        rode(mounts, &mount(2, 13));
        assert_eq!(rode(land, &[]), Some(EngineRide::FOOT));
        assert_eq!(rode(glide, &[]), ride(13, 2, false));
        assert_eq!(rode(land, &[]), Some(EngineRide::FOOT));
        assert_eq!(rode(mounts, &mount(2, 12)), ride(12, 0, true));
        assert_eq!(rode(glide, &[]), ride(12, 2, true));
        assert_eq!(rode(land, &[]), ride(12, 0, true));
    }

    #[test]
    fn pings_are_answered_with_the_world_clock() {
        let mut f = Fixture::new();
        let answer = f
            .on(net_event::PING, &[Param::F64(1234.5), Param::F64(0.0)])
            .unwrap();
        assert!(answer.others.is_empty());
        let [frame] = &answer.own[..] else {
            panic!("one frame: {answer:?}");
        };
        let (_, name, _, params) = event(&frame[0]);
        assert_eq!(name, "Ping");
        let params = net_event::parse_params(&params).unwrap();
        let [Param::F64(client), Param::F64(world)] = params[..] else {
            panic!("{params:?}");
        };
        assert_eq!(client, 1234.5, "the client's time, echoed");
        assert!((0.0..5.0).contains(&world), "the world clock: {world}");
        // Other layouts are not answered; FinishPing needs no answer.
        assert!(f.on(net_event::PING, &[Param::F32(1.0)]).is_none());
        assert!(f.on(net_event::PING, &[]).is_none());
        let finish = f
            .on(net_event::FINISH_PING, &[Param::F64(1.0), Param::F64(2.0)])
            .unwrap();
        assert!(finish.own.is_empty() && finish.others.is_empty());
    }

    #[test]
    fn the_world_time_is_sent_every_period_once_in_game() {
        let mut f = Fixture::new();
        assert_eq!(f.actions.next_due(), None, "not before the entry");
        let start = f.now;
        // The world clock's next whole minute is 60 s off (WorldClock::next_sync).
        f.actions
            .entered(start + Duration::from_secs(60), Duration::from_secs(60));
        assert_eq!(f.actions.next_due(), Some(start + Duration::from_secs(60)));
        f.later(59_000);
        assert!(f.due().is_empty());
        f.later(1_000);
        let frames = f.due();
        assert_eq!(frames.len(), 1);
        let (actor, name, component, _) = event(&frames[0][0]);
        assert_eq!(
            (actor, name.as_str(), component),
            (12, "ReceiveWorldTimeSynchronization", Some(359))
        );
        assert_eq!(f.actions.next_due(), Some(start + Duration::from_secs(120)));
        // A connection that fell far behind sends one, not a burst, and keeps to whole minutes.
        f.later(300_000);
        assert_eq!(f.due().len(), 1);
        assert_eq!(f.actions.next_due(), Some(start + Duration::from_secs(420)));
    }

    #[test]
    fn the_facing_is_relayed_when_it_changes_at_most_every_quarter_second() {
        let input = |yaw: f32| {
            vec![
                Param::F32(0.0),
                Param::F32(yaw),
                Param::Int(1),
                Param::F32(1.0),
                Param::F32(0.0),
            ]
        };
        // The yaw relayed, if any (the keys' update of the first SetInput aside).
        let relayed = |answer: Answer| -> Option<f32> {
            assert!(answer.own.is_empty(), "nothing to the player");
            let (frame, delivery) = answer
                .others
                .iter()
                .find(|(frame, _)| crate::reading::parse_input_update(&frame[0]).is_none())?;
            assert_eq!(*delivery, Delivery::Lossy);
            let (_, name, _, params) = event(&frame[0]);
            assert_eq!(name, "SetRotationLocal");
            let [Param::Quat([_, y, _, w])] = net_event::parse_params(&params).unwrap()[..] else {
                panic!("a quaternion");
            };
            Some(2.0 * y.atan2(w))
        };
        let mut f = Fixture::new();
        let first = relayed(f.on(net_event::SET_INPUT, &input(1.0)).unwrap()).unwrap();
        assert!((first - 1.0).abs() < 1e-5);
        // Unchanged: nothing, however late.
        f.later(1_000);
        assert_eq!(
            relayed(f.on(net_event::SET_INPUT, &input(1.0)).unwrap()),
            None
        );
        // Changed too soon after the last relay: held back for the next SetInput.
        f.later(100);
        let turned = f.on(net_event::SET_INPUT, &input(2.0)).unwrap();
        assert!(relayed(turned).is_some(), "1.1 s after the last relay");
        f.later(100);
        assert_eq!(
            relayed(f.on(net_event::SET_INPUT, &input(3.0)).unwrap()),
            None
        );
        f.later(150);
        let held = relayed(f.on(net_event::SET_INPUT, &input(3.0)).unwrap()).unwrap();
        assert!((held - 3.0).abs() < 1e-5);
        // A yaw that is not finite, or another layout, is not read.
        assert!(f.on(net_event::SET_INPUT, &input(f32::NAN)).is_none());
        assert!(f.on(net_event::SET_INPUT, &[Param::F32(1.0)]).is_none());
    }

    #[test]
    fn a_new_facing_is_kept_at_once_and_relayed_at_most_every_quarter_second() {
        let input = |yaw: f32| {
            vec![
                Param::F32(0.0),
                Param::F32(yaw),
                Param::Int(1),
                Param::F32(1.0),
                Param::F32(0.0),
            ]
        };
        // The yaw relayed as `SetRotationLocal`, if any (the keys' update aside).
        let rotated = |answer: &Answer| {
            answer.others.iter().find_map(|(frame, _)| {
                if crate::reading::parse_input_update(&frame[0]).is_some() {
                    return None;
                }
                let (_, name, _, params) = event(&frame[0]);
                let [Param::Quat([_, y, _, w])] = net_event::parse_params(&params).ok()?[..] else {
                    return None;
                };
                (name == "SetRotationLocal").then(|| 2.0 * y.atan2(w))
            })
        };
        let mut f = Fixture::new();
        let first = f.on(net_event::SET_INPUT, &input(0.0)).unwrap();
        assert_eq!((rotated(&first), first.facing), (Some(0.0), Some(0.0)));
        // Turned 0.1 s later: kept at once, relayed later.
        f.later(100);
        let turned = f.on(net_event::SET_INPUT, &input(1.0)).unwrap();
        assert_eq!((rotated(&turned), turned.facing), (None, Some(1.0)));
        f.later(200);
        let relayed = f.on(net_event::SET_INPUT, &input(1.0)).unwrap();
        assert!(rotated(&relayed).is_some_and(|yaw| (yaw - 1.0).abs() < 1e-5));
        assert_eq!(relayed.facing, None, "kept already");
    }

    #[test]
    fn jumps_are_relayed_with_the_jumpers_counter_and_nothing_goes_back() {
        let mut f = Fixture::new();
        // A jump: DisableWingsMovement and BeginJumpWithId come together. The first, while not
        // gliding, answers nothing; the second carries both to the others in one frame.
        let disable = f.on(net_event::DISABLE_WINGS_MOVEMENT, &[]).unwrap();
        assert!(disable.own.is_empty() && disable.others.is_empty());
        let begin = f
            .on(net_event::BEGIN_JUMP_WITH_ID, &[Param::Int64(3)])
            .unwrap();
        assert!(begin.own.is_empty() && begin.inputs == [AbilityInput::Jumped]);
        assert_eq!(
            begin.others,
            [(protocol::jump_begin_relay(ENTITY, 3), Delivery::Lossy)]
        );
        let end = f
            .on(net_event::END_JUMP_WITH_ID, &[Param::Int64(3)])
            .unwrap();
        assert!(end.own.is_empty());
        assert_eq!(
            end.others,
            [(vec![protocol::jump_end_relay(ENTITY, 3)], Delivery::Lossy)]
        );
        assert!(f.on(net_event::BEGIN_JUMP_WITH_ID, &[text("x")]).is_none());
        assert!(f.on(net_event::END_JUMP_WITH_ID, &[]).is_none());
    }

    #[test]
    fn a_jump_not_ended_lands_on_the_ground_and_a_special_is_relayed() {
        let mut f = Fixture::new();
        let landed = protocol::jump_landed(ENTITY, 4);
        // Ended before it came down: no landing.
        f.on(net_event::BEGIN_JUMP_WITH_ID, &[Param::Int64(3)]);
        f.on(net_event::END_JUMP_WITH_ID, &[Param::Int64(3)]);
        assert!(f.actions.landed(ENTITY, [0.0; 3], false).is_none());
        // Held: still rising, then on the ground, once.
        f.on(net_event::BEGIN_JUMP_WITH_ID, &[Param::Int64(4)]);
        assert!(f.actions.landed(ENTITY, [1.0, 5.0, 0.0], false).is_none());
        let answer = f.actions.landed(ENTITY, [1.0, 0.0, 0.0], false).unwrap();
        assert_eq!(answer.own, [vec![landed.clone()]]);
        assert_eq!(answer.others, [(vec![landed], Delivery::Lossy)]);
        assert!(f.actions.landed(ENTITY, [0.0; 3], false).is_none());

        // A special animation goes to the others as the client named it; another name, none.
        let special = |anim: &'static str| [text(anim), Param::Uint(1)];
        let pose = f
            .on(net_event::START_SPECIAL, &special("epicpose/default"))
            .unwrap();
        let relayed = protocol::start_client_special(ENTITY, b"epicpose/default", true);
        assert_eq!(pose.others, [(vec![relayed], Delivery::Lossy)]);
        assert!(f.on(net_event::START_SPECIAL, &special("a b")).is_none());
        assert!(f.on(net_event::START_SPECIAL, &special("")).is_none());

        // A teleport's end excuses the moves after it for a while (`host`'s `motion`).
        assert!(!f.actions.excuses(f.now));
        f.on(net_event::FINISH_TELEPORT, &[]);
        assert!(f.actions.excuses(f.now));
        f.later(3_500);
        assert!(!f.actions.excuses(f.now));
    }

    #[test]
    fn mounting_gliding_and_dismounting_follow_the_conveyance_component() {
        let mut f = Fixture::new();
        let update = |kind, slot, mask| protocol::conveyance_update(ENTITY, kind, slot, mask);
        // The rider's client is told the hide mask alone: it picks its kind itself.
        let mask = |mask| own(protocol::hide_mask_update(ENTITY, mask));
        // A mount (slot 12): to the others kind 0, the slot and the hide mask with reason 1.
        let mounted = f.on(net_event::SET_CLIENT_MOUNTED, &mount(2, 12)).unwrap();
        assert_eq!(mounted.own, mask(1));
        assert_eq!(
            mounted.others,
            [(vec![update(0, Some(12), 1)], Delivery::Reliable)]
        );
        // Gliding: kind 2, the mount's slot kept; the others see the wing event first.
        let glide = f.on(net_event::ENABLE_WINGS_MOVEMENT, &[]).unwrap();
        assert_eq!(glide.own, mask(1));
        assert_eq!(
            glide.others,
            [
                (
                    vec![protocol::wings_movement(ENTITY, true)],
                    Delivery::Lossy
                ),
                (vec![update(2, None, 1)], Delivery::Reliable),
            ]
        );
        // Enabled twice, the glide still ends on the mount.
        f.on(net_event::ENABLE_WINGS_MOVEMENT, &[]).unwrap();
        let landed = f.on(net_event::DISABLE_WINGS_MOVEMENT, &[]).unwrap();
        assert_eq!(landed.own, mask(1));
        assert_eq!(
            landed.others,
            [
                (glide_end(ENTITY), Delivery::Lossy),
                (vec![update(0, Some(12), 1)], Delivery::Reliable),
            ]
        );
        // Dismounting: on foot, reason 1 cleared, no slot.
        let off = f.on(net_event::SET_CLIENT_MOUNTED, &mount(0, 12)).unwrap();
        assert_eq!(off.own, mask(0));
        assert_eq!(
            off.others,
            [(vec![update(-1, None, 0)], Delivery::Reliable)]
        );
        // A glide on foot ends on foot.
        f.on(net_event::ENABLE_WINGS_MOVEMENT, &[]).unwrap();
        let landed = f.on(net_event::DISABLE_WINGS_MOVEMENT, &[]).unwrap();
        let foot = (vec![update(-1, None, 0)], Delivery::Reliable);
        assert_eq!((landed.own, &landed.others[1]), (mask(0), &foot));
        // A mount from a glide ends it: the gliding 0x1EA off first.
        f.on(net_event::ENABLE_WINGS_MOVEMENT, &[]).unwrap();
        let mounted = f.on(net_event::SET_CLIENT_MOUNTED, &mount(2, 12)).unwrap();
        let glide_off = (vec![protocol::glide_off(ENTITY)], Delivery::Lossy);
        assert_eq!(mounted.others[0], glide_off);
        f.on(net_event::SET_CLIENT_MOUNTED, &mount(0, 12)).unwrap();
        // The magrider (slot 22) is kind 1, the boat (14) kind 3, the slot ridden kept by the
        // world host; a slot S1 did not show changes nothing.
        let cart = f.on(net_event::SET_CLIENT_MOUNTED, &mount(2, 22)).unwrap();
        let magrider = (vec![update(1, Some(22), 1)], Delivery::Reliable);
        assert_eq!((cart.own, &cart.others[0]), (mask(1), &magrider));
        let boat = f.on(net_event::SET_CLIENT_MOUNTED, &mount(2, 14)).unwrap();
        assert_eq!(
            (&boat.others[0].0[0], boat.riding.map(|riding| riding.slot)),
            (&update(3, Some(14), 1), Some(Some(14)))
        );
        let unknown = f.on(net_event::SET_CLIENT_MOUNTED, &mount(2, 99)).unwrap();
        assert!(unknown.own.is_empty() && unknown.others.is_empty());
        assert!(
            f.on(net_event::SET_CLIENT_MOUNTED, &[Param::Uint(2)])
                .is_none()
        );
        assert!(
            f.on(net_event::SET_CLIENT_MOUNTED, &[Param::Uint(2), text("12")])
                .is_none()
        );
    }

    #[test]
    fn a_rides_change_of_the_bar_goes_with_the_conveyances_update() {
        let mut f = Fixture::new();
        let update = |kind, slot, mask| protocol::conveyance_update(ENTITY, kind, slot, mask);
        let made_up = |type_id| RawMessage {
            type_id,
            fields: Vec::new(),
        };
        let (mine, theirs) = (made_up(1), made_up(2));
        let place = |answer: &mut Answer| {
            let riding = answer.riding.unwrap();
            let bar = [mine.clone(), theirs.clone()];
            ride_frames(&mut answer.own, &mut answer.others, riding, bar);
        };
        let reliable = |message: &RawMessage| (vec![message.clone()], Delivery::Reliable);
        // A mount changes the hide mask: a launcher it puts on comes after.
        let mut mounted = f.on(net_event::SET_CLIENT_MOUNTED, &mount(2, 12)).unwrap();
        place(&mut mounted);
        let mask = |mask| vec![protocol::hide_mask_update(ENTITY, mask)];
        assert_eq!(mounted.own, [mask(1), vec![mine.clone()]]);
        let others = [reliable(&update(0, Some(12), 1)), reliable(&theirs)];
        assert_eq!(mounted.others, others);
        // A take-off leaves the mask as it was: the bar's update takes the conveyance's place,
        // after the others' wing event.
        let mut glide = f.on(net_event::ENABLE_WINGS_MOVEMENT, &[]).unwrap();
        place(&mut glide);
        assert_eq!(glide.own, [vec![mine.clone()]]);
        let wings = (
            vec![protocol::wings_movement(ENTITY, true)],
            Delivery::Lossy,
        );
        assert_eq!(glide.others, [wings, reliable(&theirs)]);
        // A dismount takes the launcher off before the conveyance goes.
        f.on(net_event::DISABLE_WINGS_MOVEMENT, &[]).unwrap();
        let mut off = f.on(net_event::SET_CLIENT_MOUNTED, &mount(0, 12)).unwrap();
        place(&mut off);
        assert_eq!(off.own, [vec![mine.clone()], mask(0)]);
        let others = [reliable(&theirs), reliable(&update(-1, None, 0))];
        assert_eq!(off.others, others);
    }

    #[test]
    fn the_hide_mask_is_the_or_of_the_active_reasons() {
        let hide =
            |hidden: u64, reason: i64| vec![Param::Int(0), Param::Uint(hidden), Param::Int(reason)];
        let mask_of = |answer: Answer| {
            assert_eq!(answer.others.len(), 1);
            assert_eq!(answer.others[0].1, Delivery::Reliable);
            assert_eq!(answer.own[0], answer.others[0].0, "the same to all");
            reading::parse_action_update(&answer.own[0][0])
                .unwrap()
                .hide_mask
                .unwrap()
        };
        let mut f = Fixture::new();
        // Build mode (8), then a mount (1): 9; build mode left: 1.
        let built = f.on(net_event::HIDE_EQUIPMENT_SLOT, &hide(2, 8)).unwrap();
        assert_eq!(mask_of(built), 8);
        let mounted = f.on(net_event::SET_CLIENT_MOUNTED, &mount(2, 12)).unwrap();
        let shown = reading::parse_action_update(&mounted.own[0][0]).unwrap();
        assert_eq!(shown.hide_mask, Some(9));
        let again = f.on(net_event::HIDE_EQUIPMENT_SLOT, &hide(2, 1)).unwrap();
        assert_eq!(mask_of(again), 9);
        let left = f.on(net_event::HIDE_EQUIPMENT_SLOT, &hide(0, 8)).unwrap();
        assert_eq!(mask_of(left), 1);
        // The banner's slot has flags of its own, which leave the weapon's alone.
        let banner = f
            .on(
                net_event::HIDE_EQUIPMENT_SLOT,
                &[Param::Int(33), Param::Uint(2), Param::Int(1)],
            )
            .unwrap();
        assert_eq!(banner.weapon_hidden, None);
        assert_eq!(banner.own[0][0], protocol::slot_hide_update(ENTITY, 33, 1));
        assert!(
            f.on(
                net_event::HIDE_EQUIPMENT_SLOT,
                &[Param::Int(53), Param::Uint(2), Param::Int(1)]
            )
            .is_none()
        );
        // A reason that is not a single bit is not read.
        for reason in [0, 3, -8, 1 << 31] {
            assert!(
                f.on(net_event::HIDE_EQUIPMENT_SLOT, &hide(2, reason))
                    .is_none()
            );
        }
        assert!(
            f.on(net_event::HIDE_EQUIPMENT_SLOT, &[Param::Int(0)])
                .is_none()
        );
    }

    #[test]
    fn interactions_are_served_or_cancelled_and_shown_to_the_others() {
        let interaction = |subject: i64, counter: i64, path: &'static str| {
            vec![Param::Int64(subject), Param::Int64(counter), text(path)]
        };
        let begun = |subject| {
            (
                vec![protocol::begin_interaction(ENTITY, subject)],
                Delivery::Lossy,
            )
        };
        let begin = net_event::BEGIN_OR_QUEUE_INTERACTION;

        // A world entity (empty path) goes to the world host, which lets a chest's stand and
        // cancels the rest; an item trvd does not serve is cancelled at once, to the player and
        // the others.
        let mut f = Fixture::new();
        let entity = f.on(begin, &interaction(500, 1, "")).unwrap();
        assert!(entity.own.is_empty());
        assert_eq!(entity.others, [begun(500)]);
        assert_eq!(entity.interactive, Some((500, 1)));
        let answer = f
            .on(begin, &interaction(500, 2, "item/consumable/x"))
            .unwrap();
        let cancel = protocol::cancel_interaction(ENTITY, 2);
        assert_eq!(answer.own, own(cancel.clone()));
        assert_eq!(answer.others, [begun(500), (vec![cancel], Delivery::Lossy)]);
        assert_eq!(f.actions.next_due(), None);
        // Its end is shown to the others.
        let end = f
            .on(
                net_event::END_OR_QUEUE_INTERACTION,
                &[Param::Int64(2), text("")],
            )
            .unwrap();
        assert!(end.own.is_empty());
        assert_eq!(
            end.others,
            [(vec![protocol::end_interaction(ENTITY)], Delivery::Lossy)]
        );
        assert_eq!(end.key_end, None);
        // A key a vault's lock takes goes to the world host, with no cancel, and so does its end.
        let key = f.on(begin, &interaction(600, 4, KEY_ITEM)).unwrap();
        assert!(key.own.is_empty());
        assert_eq!(key.interactive, Some((600, 4)));
        let end = net_event::END_OR_QUEUE_INTERACTION;
        let ended = f.on(end, &[Param::Int64(4), text(KEY_ITEM)]).unwrap();
        assert_eq!(ended.key_end, Some(4));

        // A mount: no cancel, its CooldownComplete 0.6 s later; the others' begin never dropped,
        // since it toggles their copies of the rider's mount state.
        let mut f = Fixture::new();
        let path = "collections/mount/x";
        let answer = f.on(begin, &interaction(77, 3, path)).unwrap();
        assert!(answer.own.is_empty());
        let reliably = (
            vec![protocol::begin_interaction(ENTITY, 77)],
            Delivery::Reliable,
        );
        assert_eq!(answer.others, [reliably]);
        assert_eq!(f.actions.next_due(), Some(f.now + COOLDOWN_AFTER_USE));
        f.later(599);
        assert!(f.due().is_empty());
        f.later(1);
        let cooldown =
            protocol::cooldown_complete(ENTITY, Bytes::from_static(path.as_bytes()), "", "");
        assert_eq!(f.due(), own(cooldown));
        assert_eq!(f.actions.next_due(), None);
        // An item without 0xA0 is no conveyance, whatever its path.
        for path in ["collections/mount/", "collections/pet/x"] {
            let answer = f.on(begin, &interaction(77, 4, path)).unwrap();
            assert_eq!(answer.own.len(), 1, "{path}: cancelled");
        }
        let long = format!("collections/wings/{}", "x".repeat(MAX_PATH));
        let params = [Param::Int64(77), Param::Int64(5), Param::text(long)];
        assert_eq!(f.on(begin, &params).unwrap().own.len(), 1, "cancelled");

        // The recall to the hub: TeleportTo the spawn 2.1 s later.
        let mut f = Fixture::new();
        let answer = f
            .on(begin, &interaction(88, 6, "ability_homeworld"))
            .unwrap();
        assert!(answer.own.is_empty());
        assert_eq!(answer.others, [begun(88)]);
        f.later(2_099);
        assert!(f.due().is_empty());
        f.later(1);
        assert_eq!(f.due(), own(protocol::teleport_to(ENTITY, HOME)));
        // Released before the end of the channel: no teleport.
        f.on(begin, &interaction(88, 7, "ability_homeworld"))
            .unwrap();
        f.later(88);
        let release = [Param::Int64(7), text("ability_homeworld")];
        f.on(net_event::END_OR_QUEUE_INTERACTION, &release).unwrap();
        assert_eq!(f.actions.next_due(), None);
        // Outside a hub it is a world change to the hub at the end of the channel, once.
        let answer = f
            .on_in(None, begin, &interaction(88, 8, "ability_homeworld"))
            .unwrap();
        assert!(answer.own.is_empty());
        f.later(2_099);
        assert!(f.due().is_empty() && !f.actions.take_recall());
        f.later(1);
        assert!(f.due().is_empty());
        assert!(f.actions.take_recall());
        assert!(!f.actions.take_recall());
        // Released before the end: no change.
        f.on_in(None, begin, &interaction(88, 9, "ability_homeworld"))
            .unwrap();
        let release = [Param::Int64(9), text("ability_homeworld")];
        f.on(net_event::END_OR_QUEUE_INTERACTION, &release).unwrap();
        f.later(3_000);
        assert!(f.due().is_empty() && !f.actions.take_recall());

        // The revive raises the tombstone its 0x182 named once its channel ran whole, an end
        // within the slack of its end too; released sooner, or cancelled, it raises nothing.
        let rpc = net_event::RECEIVE_ITEM_RPC_FROM_CLIENT;
        let reviver = net_event::REVIVER_COMPONENT;
        let revive = |f: &mut Fixture, counter: i64, held: u64, cancel: bool| {
            f.on(begin, &interaction(77, counter, "ability_reviver"))
                .unwrap();
            let stone = [Param::Int64(900)];
            f.on(rpc, &item_rpc_params("SetTarget", reviver, counter, &stone));
            if cancel {
                f.on(rpc, &item_rpc_params("Cancel", reviver, counter, &[]));
            }
            f.later(held);
            let release = [Param::Int64(counter), text("ability_reviver")];
            f.on(net_event::END_OR_QUEUE_INTERACTION, &release).unwrap();
            // As the game loop: the revive is taken at a drain, which comes once a timer is due.
            let due = f.actions.next_due().is_some_and(|at| at <= f.now);
            due.then(|| {
                f.due();
                f.actions.take_revive()
            })
            .flatten()
        };
        assert_eq!(revive(&mut f, 20, 4_000, false), Some(900));
        assert_eq!(revive(&mut f, 21, 3_900, false), Some(900));
        assert_eq!(revive(&mut f, 22, 3_000, false), None);
        assert_eq!(revive(&mut f, 23, 4_000, true), None);
        f.on(begin, &interaction(77, 24, "ability_reviver"))
            .unwrap();
        let stone = [Param::Int64(901)];
        f.on(rpc, &item_rpc_params("SetTarget", reviver, 24, &stone));
        f.later(4_000);
        assert!(f.due().is_empty());
        assert_eq!(f.actions.take_revive(), Some(901));

        // Too many uses waiting: the recall is cancelled instead.
        let mut f = Fixture::new();
        for counter in 0..MAX_TIMERS {
            let wings = interaction(1, counter as i64, "collections/wings/x");
            f.on(begin, &wings).unwrap();
        }
        let answer = f
            .on(begin, &interaction(88, 99, "ability_homeworld"))
            .unwrap();
        assert_eq!(answer.own, own(protocol::cancel_interaction(ENTITY, 99)));
        // Other layouts are not read.
        assert!(f.on(begin, &[Param::Int64(1), Param::Int64(2)]).is_none());
        assert!(
            f.on(net_event::END_OR_QUEUE_INTERACTION, &[text("x")])
                .is_none()
        );
        // FinishTeleport needs no answer.
        let finish = f
            .on(net_event::FINISH_TELEPORT, &[Param::Vec3f(HOME)])
            .unwrap();
        assert!(finish.own.is_empty() && finish.others.is_empty());
    }

    /// `ReceiveItemRPCFromClient (item, rpc, component, counter, payload·00)`.
    fn item_rpc_params(rpc: &str, component: i64, counter: i64, payload: &[Param]) -> Vec<Param> {
        let mut bytes = net_event::encode_params(payload);
        bytes.push(0x00);
        vec![
            Param::Int64(4_242),
            Param::text(rpc),
            Param::Int(component),
            Param::Int64(counter),
            Param::text(bytes),
        ]
    }

    /// Only a ring box's or a Pureforged item's use waits for the world host; another 0x31C item
    /// is cancelled.
    #[test]
    fn only_a_ring_box_or_a_pureforged_item_waits_and_another_consumable_is_cancelled_at_once() {
        use libretrv_content::tables::{GemTiers, ItemDef, Prefab};
        use libretrv_world::lootbox::LootboxData;
        const RINGS: &str = "
split: {common: 100, uncommon: 0, rare: 0}
amounts: {src: ours, material: {common: [1, 1], uncommon: [1, 1], rare: [1, 1]}, other: [1, 1]}
tables: {}
rings:
  src: ours
  level: 5
  qualities: [default]
  stats: {Magic: 18}
  rarities: {Zq: {src: ours, name: 0, blueprint: zq}}
";
        let used = |path: &str, tag: &str| {
            let effect = format!("{path}_effect");
            let def = ItemDef {
                spawns: vec![effect.clone()],
                ..ItemDef::new(path)
            };
            let tags = vec![tag.to_owned()];
            let prefab = Prefab {
                path: effect,
                tags,
                ..Prefab::default()
            };
            (def, prefab)
        };
        let (ring_box, ring) = used("item/zq_ringbox", "ringZqMagic");
        let (booster, boost) = used("item/zq_booster", "zq_boost");
        let items = ItemCatalog::from_items(vec![ring_box, booster]);
        let prefabs = Prefabs::from_prefabs([ring, boost]);
        let data = LootboxData::parse(RINGS).unwrap();
        let lootboxes = LootboxBook::load(&items, &GemTiers::default(), &data);
        let mut f = Fixture::new();
        let context = Context {
            entity: ENTITY,
            clock: &f.clock,
            home: Some(HOME),
            now: f.now,
            objects: &f.objects,
            blocks: &BlockCatalog::default(),
            keys: &f.keys,
            items: &items,
            prefabs: &prefabs,
            lootboxes: &lootboxes,
            recipes: &RecipeBook::default(),
            loot_tags: LootTags::builtin(),
            engine: &f.engine,
            component: None,
            catalog: None,
            kind: WorldKind::Hub,
        };
        let begin = net_event::BEGIN_OR_QUEUE_INTERACTION;
        let mut on = |counter, path| {
            let params = [Param::Int64(500), Param::Int64(counter), text(path)];
            f.actions.on_event(&context, begin, &params).unwrap()
        };
        let boosted = on(1, "item/zq_booster");
        assert_eq!(boosted.own, own(protocol::cancel_interaction(ENTITY, 1)));
        assert!(on(2, "item/zq_ringbox").own.is_empty(), "a ring box waits");
        let pureforged = "item/consumable/gearcrafting/vault/hat";
        assert!(on(3, pureforged).own.is_empty(), "a Pureforged item waits");
    }

    #[test]
    fn an_engine_run_begin_goes_to_the_inbox_with_no_swings_and_no_relay() {
        let mut f = Fixture::new();
        let begin = [Param::Int64(4_242), Param::Int64(17), text(ENGINE_ABILITY)];
        let answer = f.on(net_event::BEGIN_OR_QUEUE_INTERACTION, &begin).unwrap();
        assert!(answer.own.is_empty() && answer.others.is_empty());
        assert!(answer.strikes.is_empty() && answer.swing_begin.is_none());
        let path = ENGINE_ABILITY.to_owned();
        assert_eq!(
            answer.inputs,
            [AbilityInput::Begin {
                item: 4_242,
                counter: 17,
                path: path.clone(),
                hit: ShotHit::Full,
            }]
        );
        assert_eq!(f.actions.next_due(), None, "no swing waits");
        // Its shots and aims go the same way, never as strikes, on its counter or on its item
        // with counter 0 ...
        let (origin, direction) = ([1.0, 86.5, 2.0], [0.0, 0.0, 1.0]);
        let shot = [Param::Vec3f(origin), Param::Vec3f(direction), Param::Int(2)];
        let name = net_event::RECEIVE_ITEM_RPC_FROM_CLIENT;
        for counter in [17, 0] {
            let rpc = item_rpc_params("SetProjectileOrigin", 93, counter, &shot);
            let answer = f.on(name, &rpc).unwrap();
            assert!(answer.strikes.is_empty());
            let shot = AbilityInput::Shot {
                counter,
                origin,
                direction,
            };
            assert_eq!(answer.inputs, [shot]);
        }
        let aim = [
            Param::Vec3f([1.0, 0.0, 0.0]),
            Param::Vec3f([5.0, 85.0, 2.0]),
        ];
        let answer = f
            .on(name, &item_rpc_params("SetDirection", 183, 17, &aim))
            .unwrap();
        let aim = AbilityInput::Aim {
            counter: 17,
            direction: [1.0, 0.0, 0.0],
            target: [5.0, 85.0, 2.0],
        };
        assert_eq!(answer.inputs, [aim]);
        // A blink's has one vector, on 115.
        let blink = [Param::Vec3f([0.0, 0.0, 1.0])];
        let answer = f
            .on(name, &item_rpc_params("SetDirection", 115, 17, &blink))
            .unwrap();
        let direction = [0.0, 0.0, 1.0];
        let blink = AbilityInput::Blink {
            counter: 17,
            direction,
        };
        assert_eq!(answer.inputs, [blink]);
        // ... and its end, with no `EndInteraction` relayed.
        let end = [Param::Int64(17), text(ENGINE_ABILITY)];
        let answer = f.on(net_event::END_OR_QUEUE_INTERACTION, &end).unwrap();
        assert!(answer.others.is_empty());
        assert_eq!(
            answer.inputs,
            [AbilityInput::End {
                counter: 17,
                path,
                until: None
            }]
        );
        // A reseed goes to the inbox too.
        let answer = f.on(net_event::RESYNC_RNG, &[Param::Int64(-2)]).unwrap();
        let seed = u64::MAX - 1;
        assert_eq!(answer.inputs, [AbilityInput::Resync { seed }]);
        // A click-off goes to the world host.
        let answer = f.on(net_event::USER_REQUEST_REMOVE_EFFECT, &[Param::Int64(77)]);
        assert_eq!(answer.unwrap().click_off, [77]);
        // A basic shot routed damage only goes there with its mode, and holds no swings.
        let shot = "abilities/test/basic_shot";
        f.engine = EngineAbilities::from_paths([(shot, ShotHit::DamageOnly)]);
        let begin = [Param::Int64(4_244), Param::Int64(18), text(shot)];
        let answer = f.on(net_event::BEGIN_OR_QUEUE_INTERACTION, &begin).unwrap();
        assert!(answer.others.is_empty() && answer.swing_begin.is_none());
        let begun = AbilityInput::Begin {
            item: 4_244,
            counter: 18,
            path: shot.to_owned(),
            hit: ShotHit::DamageOnly,
        };
        assert_eq!(answer.inputs, [begun]);
    }

    /// Every class runs in full and no shot is damage-only.
    #[test]
    fn every_class_runs_in_full_and_no_shot_is_damage_only() {
        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            eprintln!("TRV_INSTALL is not set: skipped");
            return;
        };
        let root = std::path::PathBuf::from(root);
        if !root.join("manifest.txt").is_file() {
            eprintln!("no TRV install at {}: skipped", root.display());
            return;
        }
        let install = libretrv_content::Install::open(root).expect("the install opens");
        let catalog = libretrv_content::tables::ItemCatalog::load(&install).expect("the catalog");
        let roster = libretrv_world::data::Data::builtin().roster();
        let mobs: Vec<String> = roster.map(|(_, mob)| mob.prefab.clone()).collect();
        let (abilities, prefabs) =
            AbilityUses::load(&install, &catalog, mobs).expect("the abilities load");
        let engine = EngineAbilities::of(&abilities, &prefabs, &catalog);
        // Each engine-ready ability a listed class begins, but its swings, runs in full.
        let mut begun = 0;
        for class in ENGINE_CLASSES {
            let ready = abilities
                .class_abilities(class)
                .filter(|path| abilities.engine_ready(path))
                .filter_map(|path| abilities.get(path).filter(|a| engine_begins(a)));
            for ability in ready.filter(|a| !matches!(a.kind, UseKind::Melee(_))) {
                let hit = engine.runs.get(&prefab_key(&ability.path));
                assert_eq!(hit, Some(&ShotHit::Full), "{}", ability.path);
                begun += 1;
            }
        }
        assert!(begun > 0, "the listed classes begin abilities");
        let damage_only: Vec<&String> = engine
            .runs
            .iter()
            .filter(|(_, hit)| **hit == ShotHit::DamageOnly)
            .map(|(path, _)| path)
            .collect();
        assert!(damage_only.is_empty(), "damage only: {damage_only:?}");
        eprintln!(
            "{begun} class abilities and {} engine runs in all, none damage only",
            engine.runs.len()
        );
    }

    #[test]
    fn an_other_follows_a_dodge() {
        let mut f = Fixture::new();
        let begin = [Param::Int64(4_243), Param::Int64(18), text("ability_dodge")];
        let answer = f.on(net_event::BEGIN_OR_QUEUE_INTERACTION, &begin).unwrap();
        // Shown to the others, never cancelled ...
        assert!(answer.own.is_empty());
        let begun = vec![protocol::begin_interaction(ENTITY, 4_243)];
        assert_eq!(answer.others, [(begun, Delivery::Lossy)]);
        // ... and an Other for the engine, which interrupts what it runs.
        let (path, slot_type) = ("ability_dodge".into(), None);
        let other = AbilityInput::Other {
            counter: 18,
            path,
            slot_type,
        };
        assert_eq!(answer.inputs, [other]);
        // Its end is relayed and goes nowhere else.
        let end = [Param::Int64(18), text("ability_dodge")];
        let answer = f.on(net_event::END_OR_QUEUE_INTERACTION, &end).unwrap();
        assert!(answer.inputs.is_empty());
        assert_eq!(answer.others.len(), 1);
    }

    #[test]
    fn block_items_and_the_block_tool_are_served_and_their_rpcs_become_build_requests() {
        let begin = net_event::BEGIN_OR_QUEUE_INTERACTION;
        let rpc = net_event::RECEIVE_ITEM_RPC_FROM_CLIENT;
        let interaction = |counter: i64, path: &'static str| {
            vec![Param::Int64(4_242), Param::Int64(counter), text(path)]
        };
        let block = "placeable/block/color/blue_01";
        let mut f = Fixture::new();
        // A block item and the block tool are not cancelled; another placeable still is.
        for (counter, path) in [(1, block), (2, net_event::DELETE_BLOCK_ITEM)] {
            let answer = f.on(begin, &interaction(counter, path)).unwrap();
            assert!(answer.own.is_empty(), "{path}");
            assert_eq!(answer.others.len(), 1, "{path}: only the begin is shown");
        }
        let answer = f
            .on(begin, &interaction(3, "placeable/crafting/forge_basic"))
            .unwrap();
        assert_eq!(answer.own, own(protocol::cancel_interaction(ENTITY, 3)));
        // An item that places an object is served; its SetPlacement places the object, turned by
        // the fourth parameter.
        let answer = f.on(begin, &interaction(4, STATION_ITEM)).unwrap();
        assert!(answer.own.is_empty(), "not cancelled");
        let turned = [
            Param::Vec3([71, 91, -12]),
            Param::Vec3([71, 91, -12]),
            Param::Int(0),
            Param::Int(1),
        ];
        let answer = f
            .on(rpc, &item_rpc_params("SetPlacement", 50, 4, &turned))
            .unwrap();
        assert_eq!(
            answer.builds,
            [BuildRequest::PlaceObject {
                pos: [71, 91, -12],
                item: Bytes::from_static(STATION_ITEM.as_bytes()),
                orientation: 1,
            }]
        );

        // SetPlacement of the block's interaction places the held block at its first vec3.
        let placement = [
            Param::Vec3([70, 91, -12]),
            Param::Vec3([70, 91, -12]),
            Param::Int(0),
            Param::Int(0),
        ];
        let answer = f
            .on(rpc, &item_rpc_params("SetPlacement", 50, 1, &placement))
            .unwrap();
        assert!(answer.own.is_empty() && answer.others.is_empty());
        assert_eq!(
            answer.builds,
            [BuildRequest::Place {
                pos: [70, 91, -12],
                item: Bytes::from_static(block.as_bytes()),
                to: None,
                tool: 0,
            }]
        );
        // The block tool's RPCs: damage, destruction, and the target, which needs nothing.
        let hit = [Param::List(vec![
            Param::Vec3([1, 2, 3]),
            Param::Vec3([1, 3, 3]),
        ])];
        let answer = f
            .on(rpc, &item_rpc_params("DamageBlocks", 69, 2, &hit))
            .unwrap();
        assert_eq!(
            answer.builds,
            [BuildRequest::Damage {
                positions: vec![[1, 2, 3], [1, 3, 3]]
            }]
        );
        let target = [Param::Vec3([1, 2, 3])];
        let answer = f
            .on(
                rpc,
                &item_rpc_params("ConfirmBlockDestruction", 69, 2, &target),
            )
            .unwrap();
        assert_eq!(answer.builds, [BuildRequest::Destroy { pos: [1, 2, 3] }]);
        let answer = f
            .on(rpc, &item_rpc_params("SetTarget", 69, 2, &target))
            .unwrap();
        assert!(answer.builds.is_empty() && answer.own.is_empty());

        // The RPCs of another interaction, or of an unknown one, place and break nothing.
        for (name, counter, payload) in [
            ("SetPlacement", 2, &placement[..]),
            ("SetPlacement", 9, &placement[..]),
            ("ConfirmBlockDestruction", 1, &target[..]),
            ("DamageBlocks", 3, &hit[..]),
            ("SetPlacement", 1, &target[..]),
        ] {
            let answer = f
                .on(rpc, &item_rpc_params(name, 50, counter, payload))
                .unwrap();
            assert!(answer.builds.is_empty(), "{name} {counter}");
        }

        // Only the last MAX_HELD interactions are remembered.
        for counter in 10..10 + MAX_HELD as i64 {
            f.on(begin, &interaction(counter, block)).unwrap();
        }
        let answer = f
            .on(rpc, &item_rpc_params("SetPlacement", 50, 1, &placement))
            .unwrap();
        assert!(answer.builds.is_empty(), "forgotten");
        let answer = f
            .on(rpc, &item_rpc_params("SetPlacement", 50, 10, &placement))
            .unwrap();
        assert_eq!(answer.builds.len(), 1);
    }

    #[test]
    fn set_mode_is_answered_with_the_quick_slot_mode() {
        let mut f = Fixture::new();
        let answer = f.on(net_event::SET_MODE, &[Param::Int(1)]).unwrap();
        let update = protocol::build_mode_update(ENTITY, 1);
        assert_eq!(answer.own, own(update.clone()));
        assert_eq!(answer.others, [(vec![update], Delivery::Reliable)]);
        assert_eq!(answer.inputs, [AbilityInput::Mode(1)]);
        for params in [vec![Param::Int(4)], vec![Param::Int(-1)], Vec::new()] {
            assert!(f.on(net_event::SET_MODE, &params).is_none(), "{params:?}");
        }
    }

    #[test]
    fn a_fixture_quick_slot_is_set_once_in_build_mode_and_emptied_at_minus_one() {
        let mut f = Fixture::new();
        let event = net_event::SET_FIXTURE_QUICK_SLOT_AND_MODE;
        let answer = f.on(event, &[Param::Int(12)]).unwrap();
        assert_eq!(
            answer.own,
            own(protocol::fixture_slot_update(ENTITY, Some(1), 12))
        );
        let others = protocol::build_mode_update(ENTITY, 1);
        assert_eq!(answer.others, [(vec![others], Delivery::Reliable)]);
        assert_eq!(answer.inputs, [AbilityInput::Mode(1)]);
        // Held: another slot changes nothing; -1 empties it, then -1 again changes nothing.
        assert!(f.on(event, &[Param::Int(13)]).is_none());
        let answer = f.on(event, &[Param::Int(-1)]).unwrap();
        assert_eq!(
            answer.own,
            own(protocol::fixture_slot_update(ENTITY, None, -1))
        );
        assert!(answer.others.is_empty() && answer.inputs.is_empty());
        for params in [vec![Param::Int(-1)], vec![Param::Int(-5)], Vec::new()] {
            assert!(f.on(event, &params).is_none(), "{params:?}");
        }
    }

    #[test]
    fn new_movement_keys_reach_the_others_with_their_locomotion_state() {
        let mut f = Fixture::new();
        let input = |keys| {
            [
                Param::F32(0.0),
                Param::F32(0.5),
                Param::Int(keys),
                Param::F32(1.0),
                Param::F32(0.0),
            ]
        };
        let keys_of = |answer: &Answer| -> Vec<(i64, i64)> {
            answer
                .others
                .iter()
                .flat_map(|(frame, _)| frame)
                .filter_map(crate::reading::parse_input_update)
                .map(|(_, keys, state)| (keys, state))
                .collect()
        };
        // The first SetInput tells the keys, reliably; the same keys again tell nothing.
        let answer = f.on(net_event::SET_INPUT, &input(1)).unwrap();
        assert_eq!(keys_of(&answer), [(1, 2)]);
        assert!(
            answer
                .others
                .iter()
                .any(|(frame, delivery)| *delivery == Delivery::Reliable
                    && crate::reading::parse_input_update(&frame[0]).is_some())
        );
        let answer = f.on(net_event::SET_INPUT, &input(1)).unwrap();
        assert!(keys_of(&answer).is_empty());
        // A stop, then keys out of range are ignored.
        assert_eq!(
            keys_of(&f.on(net_event::SET_INPUT, &input(0)).unwrap()),
            [(0, 8)]
        );
        assert!(keys_of(&f.on(net_event::SET_INPUT, &input(-1)).unwrap()).is_empty());
        assert!(keys_of(&f.on(net_event::SET_INPUT, &input(1 << 20)).unwrap()).is_empty());
    }

    #[test]
    fn an_emote_is_relayed_to_the_others() {
        let mut f = Fixture::new();
        let answer = f.on(net_event::START_EMOTE, &[Param::Int(5)]).unwrap();
        assert!(answer.own.is_empty());
        assert_eq!(
            answer.others,
            [(vec![protocol::start_emote(ENTITY, 5)], Delivery::Lossy)]
        );
        for params in [vec![Param::Int(0)], vec![Param::Int(12)], Vec::new()] {
            assert!(
                f.on(net_event::START_EMOTE, &params).is_none(),
                "{params:?}"
            );
        }
        assert!(net_event::ACTION_EVENTS.contains(&net_event::START_EMOTE));
    }

    #[test]
    fn the_world_clock_reads_the_worlds_age_and_syncs_on_whole_minutes() {
        let born = std::time::Instant::now();
        let clock = WorldClock::new(born);
        let at = |seconds: f64| born + Duration::from_secs_f64(seconds);
        assert!((clock.at(at(130.5)) - 130.5).abs() < 1e-9);
        let minute = Duration::from_secs(60);
        assert!((clock.at(clock.next_sync(at(130.5), minute)) - 180.0).abs() < 1e-6);
        assert!((clock.at(clock.next_sync(at(180.0), minute)) - 180.0).abs() < 1e-6);
    }

    #[test]
    fn a_clicked_basic_attack_swings_once() {
        let begin = net_event::BEGIN_OR_QUEUE_INTERACTION;
        let mut f = Fixture::new();
        let start = f.now;
        f.on(
            begin,
            &[
                Param::Int64(900),
                Param::Int64(4),
                text("abilities/knight/basic_attack_melee"),
            ],
        )
        .unwrap();
        // Released 50 ms later, before the first swing is due: that swing still runs, and no other.
        f.now = start + Duration::from_millis(50);
        f.on(
            net_event::END_OR_QUEUE_INTERACTION,
            &[Param::Int64(4), text("")],
        )
        .unwrap();
        assert_eq!(f.actions.next_due(), Some(start + FIRST_SWING));
        assert_eq!(
            f.actions.strikes(start + Duration::from_secs(3)),
            [Strike::Swing { yaw: None }]
        );
        assert_eq!(f.actions.next_due(), None);
    }

    /// A held attack's swings follow their animations' hit and `interruptible` times over the rate.
    #[test]
    fn a_held_attack_follows_its_swing_animations() {
        let interaction = |counter: i64| {
            vec![
                Param::Int64(900),
                Param::Int64(counter),
                text("abilities/knight/basic_melee"),
            ]
        };
        let mut f = Fixture::new();
        let start = f.now;
        let answer = f
            .on(net_event::BEGIN_OR_QUEUE_INTERACTION, &interaction(7))
            .unwrap();
        assert_eq!(
            answer.swing_begin,
            Some((7, Bytes::from_static(b"abilities/knight/basic_melee")))
        );
        // Until the world host answers, nothing swings.
        assert_eq!(f.actions.next_due(), Some(start + FIRST_SWING));
        assert!(f.actions.attacks(start + ms(100)).is_empty());
        // Twice as fast: the left swing's hit at 0.15 s, the right one from 0.25 s with hits at
        // 0.35 and 0.55, the left again from 0.65 with its hit at 0.8.
        f.actions.set_plan(
            7,
            Some(SwingPlan {
                start: 0,
                variants: vec![
                    planned(&[0.3], 0.5, 1, 2.0),
                    planned(&[0.2, 0.6], 0.8, 0, 2.0),
                ],
            }),
        );
        f.actions.set_plan(7, None);
        let hits = |f: &mut Fixture, at: u64| -> Vec<(usize, usize, u64)> {
            f.actions
                .attacks(start + ms(at))
                .into_iter()
                .map(|attack| {
                    let timed = attack.timed.unwrap();
                    let began = timed.began.duration_since(start.into_std()).as_millis();
                    (timed.variant, timed.hit, u64::try_from(began).unwrap())
                })
                .collect()
        };
        assert_eq!(f.actions.next_due(), Some(start + ms(150)));
        assert!(hits(&mut f, 149).is_empty());
        assert_eq!(hits(&mut f, 150), [(0, 0, 0)]);
        assert_eq!(f.actions.next_due(), Some(start + ms(250)));
        assert_eq!(hits(&mut f, 560), [(1, 0, 250), (1, 1, 250)]);
        // Released at 0.7 s: the swing begun at 0.65 plays out; the next, due at 0.9, does not
        // begin.
        f.now = start + ms(700);
        f.on(
            net_event::END_OR_QUEUE_INTERACTION,
            &[Param::Int64(7), text("")],
        )
        .unwrap();
        assert_eq!(hits(&mut f, 800), [(0, 0, 650)]);
        assert!(hits(&mut f, 5000).is_empty());
        assert_eq!(f.actions.next_due(), None);
        // Without a plan, the fixed cadence.
        f.now = start + ms(6000);
        f.on(net_event::BEGIN_OR_QUEUE_INTERACTION, &interaction(8))
            .unwrap();
        f.actions.set_plan(8, None);
        let fixed = f.actions.attacks(f.now + FIRST_SWING);
        assert_eq!(fixed.len(), 1);
        assert_eq!(fixed[0].timed, None);
    }

    /// A swing's key fires as often as its variant plays, not by the hold.
    #[test]
    fn a_swings_key_follows_the_swing_and_not_the_hold() {
        let interaction = |counter: i64| {
            vec![
                Param::Int64(900),
                Param::Int64(counter),
                text("abilities/knight/basic_melee"),
            ]
        };
        let plan = SwingPlan {
            start: 0,
            variants: vec![
                planned(&[0.3], 0.5, 1, 1.0),
                PlannedSwing {
                    keys: vec![(0.5, "burst".to_owned())],
                    ..planned(&[0.6, 0.8], 1.0, 0, 1.0)
                },
            ],
        };
        let mut f = Fixture::new();
        let start = f.now;
        f.on(net_event::BEGIN_OR_QUEUE_INTERACTION, &interaction(7))
            .unwrap();
        f.actions.set_plan(7, Some(plan.clone()));
        f.now = start + ms(450);
        f.on(
            net_event::END_OR_QUEUE_INTERACTION,
            &[Param::Int64(7), text("")],
        )
        .unwrap();
        f.actions.attacks(start + ms(5000));
        assert!(f.actions.text_keys.is_empty());
        assert_eq!(f.actions.next_due(), None);
        // Released at 0.55 s: the swing begun at 0.5 s fires its key at 1 s, before its hits.
        f.now = start + ms(6000);
        let start = f.now;
        f.on(net_event::BEGIN_OR_QUEUE_INTERACTION, &interaction(8))
            .unwrap();
        f.actions.set_plan(8, Some(plan));
        f.now = start + ms(550);
        f.on(
            net_event::END_OR_QUEUE_INTERACTION,
            &[Param::Int64(8), text("")],
        )
        .unwrap();
        assert_eq!(f.actions.attacks(start + ms(500)).len(), 1);
        assert_eq!(f.actions.next_due(), Some(start + ms(1000)));
        assert!(f.actions.attacks(start + ms(1000)).is_empty());
        assert_eq!(f.actions.text_keys, ["burst"]);
        assert_eq!(f.actions.next_due(), Some(start + ms(1100)));
        assert_eq!(f.actions.attacks(start + ms(5000)).len(), 2);
        assert_eq!(f.actions.text_keys, ["burst"]);
        assert_eq!(f.actions.next_due(), None);
    }

    /// A class ability with a swing plan strikes at its swing's hits over the rate, once each,
    /// whatever its end; without a plan, once after [`FIRST_SWING`].
    #[test]
    fn a_class_ability_strikes_at_its_animation_s_hits() {
        let interaction = |counter: i64| {
            vec![
                Param::Int64(900),
                Param::Int64(counter),
                text("abilities/candybarbarian/swirlwind"),
            ]
        };
        let mut f = Fixture::new();
        let start = f.now;
        let answer = f
            .on(net_event::BEGIN_OR_QUEUE_INTERACTION, &interaction(5))
            .unwrap();
        assert_eq!(
            answer.swing_begin,
            Some((5, Bytes::from_static(b"abilities/candybarbarian/swirlwind")))
        );
        assert!(f.actions.attacks(start + ms(100)).is_empty());
        // Two hits, at 0.567 and 0.9 s of the animation, at speed 1.5.
        f.actions.set_plan(
            5,
            Some(SwingPlan {
                start: 0,
                variants: vec![planned(&[0.567, 0.9], 0.633, 0, 1.5)],
            }),
        );
        f.now = start + ms(50);
        f.on(
            net_event::END_OR_QUEUE_INTERACTION,
            &[Param::Int64(5), text("")],
        )
        .unwrap();
        assert_eq!(f.actions.next_due(), Some(start + ms(378)));
        assert!(f.actions.attacks(start + ms(377)).is_empty());
        let hit = |attacks: Vec<Attack>| -> Vec<(Strike, Option<usize>)> {
            attacks
                .into_iter()
                .map(|attack| (attack.strike, attack.timed.map(|timed| timed.hit)))
                .collect()
        };
        assert_eq!(
            hit(f.actions.attacks(start + ms(378))),
            [(Strike::Ability, Some(0))]
        );
        assert_eq!(
            hit(f.actions.attacks(start + ms(1000))),
            [(Strike::Ability, Some(1))]
        );
        assert!(f.actions.attacks(start + ms(5000)).is_empty());
        assert_eq!(f.actions.next_due(), None);
        // Without a plan: once, after FIRST_SWING.
        f.on(net_event::BEGIN_OR_QUEUE_INTERACTION, &interaction(6))
            .unwrap();
        f.actions.set_plan(6, None);
        assert_eq!(
            hit(f.actions.attacks(f.now + FIRST_SWING)),
            [(Strike::Ability, None)]
        );
    }

    fn planned(hits: &[f32], next_at: f32, after: usize, rate: f32) -> PlannedSwing {
        PlannedSwing {
            keys: Vec::new(),
            hits: hits.to_vec(),
            next_at,
            after,
            rate,
        }
    }

    fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    #[test]
    fn held_basic_attacks_swing_until_their_end_and_abilities_strike_once() {
        let interaction = |counter: i64, path: &'static str| {
            vec![Param::Int64(900), Param::Int64(counter), text(path)]
        };
        let begin = net_event::BEGIN_OR_QUEUE_INTERACTION;
        let mut f = Fixture::new();
        let start = f.now;
        // The facing comes from SetInput.
        let input = [
            Param::F32(0.0),
            Param::F32(1.25),
            Param::Int(0),
            Param::F32(1.0),
            Param::F32(0.0),
        ];
        f.on(net_event::SET_INPUT, &input).unwrap();
        // A basic attack is not cancelled, and nothing is due before its first swing.
        let answer = f
            .on(
                begin,
                &interaction(7, "abilities/knight/basic_attack_melee"),
            )
            .unwrap();
        assert!(answer.own.is_empty() && answer.strikes.is_empty());
        assert_eq!(f.actions.next_due(), Some(start + FIRST_SWING));
        assert!(f.actions.strikes(start + FIRST_SWING / 2).is_empty());
        // Held for a second: swings at 0.3, 0.7 and 1.1 s; the end at 1.0 s lets the one due
        // within the grace run, and no more.
        let swing = Strike::Swing { yaw: Some(1.25) };
        assert_eq!(
            f.actions.attacks(start + FIRST_SWING),
            [Attack {
                strike: swing.clone(),
                ability: Some(Bytes::from_static(b"abilities/knight/basic_attack_melee")),
                counter: Some(7),
                timed: None,
            }]
        );
        assert_eq!(
            f.actions.strikes(start + FIRST_SWING + SWING_PERIOD),
            std::slice::from_ref(&swing)
        );
        f.now = start + Duration::from_millis(1000);
        f.on(
            net_event::END_OR_QUEUE_INTERACTION,
            &[Param::Int64(7), text("")],
        )
        .unwrap();
        assert_eq!(f.actions.strikes(start + Duration::from_secs(5)), [swing]);
        assert_eq!(f.actions.next_due(), None);

        // Another class ability strikes once, near everything; dodges are left alone.
        let answer = f
            .on(begin, &interaction(8, "abilities/knight/shieldbash"))
            .unwrap();
        assert!(answer.own.is_empty());
        let answer = f.on(begin, &interaction(9, "ability_dodge")).unwrap();
        assert!(answer.own.is_empty());
        assert_eq!(f.actions.next_due(), Some(f.now + FIRST_SWING));
        assert_eq!(
            f.actions.attacks(f.now + FIRST_SWING),
            [Attack {
                strike: Strike::Ability,
                ability: Some(Bytes::from_static(b"abilities/knight/shieldbash")),
                counter: Some(8),
                timed: None,
            }]
        );
        assert_eq!(f.actions.next_due(), None);

        // A basic attack whose end never comes stops after MAX_HOLD.
        f.on(begin, &interaction(10, "abilities/knight/basic_attack"))
            .unwrap();
        let swings = f
            .actions
            .strikes(f.now + MAX_HOLD + Duration::from_secs(10));
        assert_eq!(
            swings.len(),
            ((MAX_HOLD - FIRST_SWING).as_millis() / SWING_PERIOD.as_millis() + 1) as usize
        );
        assert_eq!(f.actions.next_due(), None);
    }

    #[test]
    fn a_projectile_origin_is_a_shot_and_other_item_rpcs_get_nothing() {
        let rpc = |name: &'static str, payload: Vec<u8>| {
            vec![
                Param::Int64(4242),
                text(name),
                Param::Int(93),
                Param::Int64(17),
                Param::text(payload),
            ]
        };
        let mut payload = net_event::encode_params(&[
            Param::Vec3f([1.0, 86.5, 2.0]),
            Param::Vec3f([0.0, 0.0, 1.0]),
        ]);
        payload.push(0x00);
        let mut f = Fixture::new();
        let name = net_event::RECEIVE_ITEM_RPC_FROM_CLIENT;
        // Each one on component 93 is a draw for the inbox, with no drain of its own.
        let drawn = [AbilityInput::Shot {
            counter: 17,
            origin: [1.0, 86.5, 2.0],
            direction: [0.0, 0.0, 1.0],
        }];
        // Without a class ability begun, a shot strikes nothing.
        let answer = f
            .on(name, &rpc("SetProjectileOrigin", payload.clone()))
            .unwrap();
        assert!(answer.strikes.is_empty() && answer.inputs.is_empty());
        assert_eq!(answer.draws, drawn);
        // Within one (counter 17), it is the ability's hit, and the ability's swings are dropped.
        let begin = [
            Param::Int64(4242),
            Param::Int64(17),
            text("abilities/shadowhunter/basic_attack"),
        ];
        f.on(net_event::BEGIN_OR_QUEUE_INTERACTION, &begin).unwrap();
        assert_eq!(f.actions.next_due(), Some(f.now + FIRST_SWING));
        // A launcher's (273) only draws, a class ability open or not.
        let mut launched = rpc("SetProjectileOrigin", payload.clone());
        launched[2] = Param::Int(net_event::LAUNCHER_COMPONENT);
        let answer = f.on(name, &launched).unwrap();
        assert!(answer.strikes.is_empty());
        assert_eq!(answer.draws, drawn);
        let answer = f
            .on(name, &rpc("SetProjectileOrigin", payload.clone()))
            .unwrap();
        // With the ability it is of, which says what it does to blocks.
        assert_eq!(
            answer.strikes,
            [Attack {
                strike: Strike::Shot {
                    origin: [1.0, 86.5, 2.0],
                    direction: [0.0, 0.0, 1.0]
                },
                ability: Some(Bytes::from_static(b"abilities/shadowhunter/basic_attack")),
                counter: Some(17),
                timed: None,
            }]
        );
        assert!(answer.own.is_empty() && answer.others.is_empty());
        assert_eq!(answer.draws, drawn);
        assert_eq!(
            f.actions.next_due(),
            None,
            "no swings for a shooting attack"
        );
        // At most SHOTS_PER_SECOND strike in a second, and each draws.
        let shots = (0..SHOTS_PER_SECOND * 2)
            .filter(|_| {
                let answer = f
                    .on(name, &rpc("SetProjectileOrigin", payload.clone()))
                    .unwrap();
                assert_eq!(answer.draws, drawn);
                !answer.strikes.is_empty()
            })
            .count();
        assert_eq!(shots, SHOTS_PER_SECOND as usize - 1);
        // So does one on the 0x222's component, on the 0xBE's as a charged shot, and on the
        // 0x2FC's, as a fan's.
        let mut other = rpc("SetProjectileOrigin", payload.clone());
        other[2] = Param::Int(273);
        assert_eq!(f.on(name, &other).unwrap().draws, drawn);
        other[2] = Param::Int(net_event::CHARGED_COMPONENT);
        let charged = AbilityInput::ChargedShot {
            counter: 17,
            origin: [1.0, 86.5, 2.0],
            direction: [0.0, 0.0, 1.0],
        };
        assert_eq!(f.on(name, &other).unwrap().draws, [charged]);
        other[2] = Param::Int(net_event::FAN_COMPONENT);
        assert_eq!(
            f.on(name, &other).unwrap().draws,
            [AbilityInput::FanShot {
                item: 4242,
                path: String::new(),
                counter: 17,
                origin: [1.0, 86.5, 2.0],
                direction: [0.0, 0.0, 1.0],
            }]
        );
        for (rpc_name, payload) in [
            ("VerifySlot", vec![0x00, 0x00, 0x00]),
            ("SetProjectileOrigin", vec![0x07]),
        ] {
            let answer = f.on(name, &rpc(rpc_name, payload)).unwrap();
            assert!(answer.strikes.is_empty() && answer.own.is_empty());
            assert!(answer.draws.is_empty());
        }
        // Parameters in another layout get nothing either.
        let answer = f.on(name, &[Param::Int(1)]).unwrap();
        assert!(answer.strikes.is_empty());
    }

    #[test]
    fn relays_in_flight_are_bounded_per_connection() {
        let in_flight = Arc::new(AtomicUsize::new(0));
        let held: Vec<RelaySlot> = (0..RELAYS_IN_FLIGHT)
            .map(|_| RelaySlot::take(&in_flight).unwrap())
            .collect();
        assert!(RelaySlot::take(&in_flight).is_none());
        drop(held);
        assert_eq!(in_flight.load(Ordering::Acquire), 0);
        assert!(RelaySlot::take(&in_flight).is_some());
    }
}

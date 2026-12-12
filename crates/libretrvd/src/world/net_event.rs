//! `WORLD_NET_EVENT`: named game events with a typed parameter list, sent both ways on the world
//! connection (docs/research/p1-message-layer.md section 3.2, schema `messages/world.yaml`).
//!
//! The message carries the actor entity in field 0, the parameters in field 1, the event name in
//! field 2 and, in field 4, the id of the actor's component that handles the event (0, and the
//! field left out, for the entity itself; docs/research/s7-net-events.md section 3.2). Field 3, an
//! optional Int32 of the 103-457 exe whose meaning is UNKNOWN, is in no capture, and trvd leaves
//! it out. The parameters are a `NetEventParams` blob, which [`libretrv_codec::netevent`] reads and
//! writes for trvd, libretrv-client and libretrv-tools alike; this module re-exports that codec
//! ([`Param`], [`parse_params`], [`encode_params`], [`describe_kinds`] and the rest) and adds what
//! trvd knows of the events themselves.
//!
//! Field 4 of an event trvd names comes from schema set exe-103-457 (`netevents.yaml`, through
//! the generated `net_events`) where the set gives the event a component, and is checked there when
//! trvd is built. The set gives one only where a single component handles the event (or, for an
//! event the client only sends, where the S7 catalogue showed it, OBSERVED). Three events trvd
//! names have none: `Ping` (only S7 shows the name) and `CooldownComplete` (which 0x112's slot 21
//! handles, docs/research/abilities-icemage.md section 1.1) keep the value S7 showed, and
//! `ReceiveEffectRPC` the value the hub-world golden showed.

use libretrv_codec::generated::exe_103_457::net_events;
use libretrv_content::tables::{
    BROADCAST_COMPONENT, CLUB_CARD_COMPONENT, COIN_COMPONENT, LOCKBOX_COMPONENT,
    TERRAFORMER_COMPONENT, UNLOCKER_COMPONENT,
};

pub use libretrv_codec::netevent::{
    Kind, MAX_LIST_DEPTH, MAX_PARAMS, MAX_PARAMS_IN_ALL, Param, ParamsError, describe_kinds,
    encode_params, kind_names, parse_params, parse_params_as,
};

/// Field 4 of event `name` in schema set exe-103-457: the component that handles it, as the
/// generated `net_events::component` gives it. Evaluated when trvd is built, so that a set that
/// no longer gives the event a component stops the build instead of changing the wire.
const fn component(name: &str) -> u32 {
    let events = net_events::SIGNATURES;
    let mut at = 0;
    while at < events.len() {
        if same_name(events[at].name, name) {
            let Some(component) = events[at].component else {
                panic!("exe-103-457 gives the event no component");
            };
            return component;
        }
        at += 1;
    }
    panic!("exe-103-457 has no such event");
}

/// `a == b`, which `const fn` cannot write.
const fn same_name(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut at = 0;
    while at < a.len() {
        if a[at] != b[at] {
            return false;
        }
        at += 1;
    }
    true
}

/// The event that switches the player's class (P1's hotkeys, msg §3.2).
pub const SET_CLASS: &str = "SetClass";

/// The Subclasses window's request, `SetSubclass (int class, int subclass, bool force)` on the
/// own player, field 4 = 10 (FACT, `FUN_140643da0`; `crate::world::host`'s `subclass` module).
pub const SET_SUBCLASS: &str = "SetSubclass";

/// The tutorial's class picker's pick, `UnlockStarterClass (string product)` on the own player,
/// field 4 = 10, before its `SetClass` (OBSERVED, `PLAYERCLASS_candybarbarian`;
/// `crate::world::host`'s `starter` module).
pub const UNLOCK_STARTER_CLASS: &str = "UnlockStarterClass";

/// The picker's close, `SetStarterClassSelected ()` on the own player, field 4 = 10, after the
/// pick's `SetClass` (OBSERVED).
pub const SET_STARTER_CLASS_SELECTED: &str = "SetStarterClassSelected";

/// The class list's sort, `SetClassSortOption (int)` on the own player, field 4 = 10 (OBSERVED 0
/// in na, 1 in aw; FACT, it writes 0x14 f13, `FUN_1406468e0`).
pub const SET_CLASS_SORT_OPTION: &str = "SetClassSortOption";

/// The class and subclass of a `SetSubclass`: its first two parameters, integers of any kind; the
/// force flag after them is the authority's own and is not read (ours).
#[must_use]
pub(crate) fn set_subclass_classes(params: &[Param]) -> Option<(i64, i64)> {
    match params {
        [class, subclass, ..] => Some((class.as_i64()?, subclass.as_i64()?)),
        _ => None,
    }
}

/// The game menu's hub entry, an event on the own player without parameters (FACT, its sender
/// `FUN_1408cc8e0`, docs/research/w1-world-change-and-atlas.md section 3.3): outside the hub, a
/// world change to the hub (`crate::travel`).
pub const ASSIGN_TO_HUB_WORLD: &str = "AssignToHubWorld";

/// Field 4 of `SetClass` and of the server's answers to it: 10, the class progression 0x14, the
/// set's component of `SetClass` (P1 has it "from real captures", msg §3.2; OBSERVED,
/// s1-gameplay-messages section 4.3).
pub const SET_CLASS_CONSTANT: u32 = component(SET_CLASS);

/// The server's class-switch answers to the switcher, in order (OBSERVED,
/// s1-gameplay-messages section 4.3; `crate::protocol::class_switch_reply`).
pub const PLAY_INIT_SOUND: &str = "PlayInitSound";
/// See [`PLAY_INIT_SOUND`].
pub const ON_CLASS_CHANGE_COMPLETE: &str = "OnClassChangeComplete";
/// See [`PLAY_INIT_SOUND`].
pub const ON_SUBCLASS_CHANGE_COMPLETE: &str = "OnSubclassChangeComplete";

/// The real client's movement tick, sent every 0.205 s whether the player moves or not
/// (OBSERVED, s1-gameplay-messages section 3.1).
pub const MOVEMENT_UPDATE: &str = "MovementUpdate";

/// The server's answer to each `MovementUpdate`, to the mover only (OBSERVED).
pub const CONFIRM: &str = "Confirm";

/// Field 4 of `MovementUpdate` and `Confirm`: 28, the set's component of `MovementUpdate`
/// (OBSERVED in S7's catalogue, since the client only sends it).
pub const MOVEMENT_CONSTANT: u32 = component(MOVEMENT_UPDATE);

/// The class number of a `SetClass` event: its first parameter, an integer (P1 writes
/// `int class, uint 0`; msg §3.2); INFERRED: any integer kind is taken and the second ignored.
#[must_use]
pub(crate) fn set_class_number(params: &[Param]) -> Option<i64> {
    params.first()?.as_i64()
}

/// The parameters of a `SetClass` event as P1 and the real client send it: `(int class, uint 0)`
/// (P1; OBSERVED in S1, s1-gameplay-messages section 4.1). For test clients.
#[must_use]
pub fn set_class_params(class: i64) -> Vec<u8> {
    encode_params(&[Param::Int(class), Param::Uint(0)])
}

/// A `MovementUpdate` as the real client sends it (OBSERVED, s1-gameplay-messages section 3.1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MovementUpdate {
    /// Where the player stands, in blocks, y up.
    pub position: [f32; 3],
    /// Its velocity, in blocks per second.
    pub velocity: [f32; 3],
    /// The client's clock in seconds, which `Confirm` repeats.
    pub time: f64,
    /// Seconds since the previous `MovementUpdate`.
    pub interval: f32,
}

/// Reads `MovementUpdate`'s parameters: vec3f position, vec3f velocity, f64 time, f32 interval,
/// 40 bytes (OBSERVED). `None` for any other list.
#[must_use]
pub fn movement_update(params: &[Param]) -> Option<MovementUpdate> {
    match params {
        [
            Param::Vec3f(position),
            Param::Vec3f(velocity),
            Param::F64(time),
            Param::F32(interval),
        ] => Some(MovementUpdate {
            position: *position,
            velocity: *velocity,
            time: *time,
            interval: *interval,
        }),
        _ => None,
    }
}

/// The parameters of a [`MovementUpdate`], for test clients.
#[must_use]
pub fn movement_update_params(update: &MovementUpdate) -> Vec<u8> {
    encode_params(&[
        Param::Vec3f(update.position),
        Param::Vec3f(update.velocity),
        Param::F64(update.time),
        Param::F32(update.interval),
    ])
}

// game actions (docs/research/s7-net-events.md; crate::world::actions)

/// The client's world ping, `(f64 client time, f64 0.0)`, about every 0.2 s, and the server's
/// answer of the same name (OBSERVED, s7-net-events section 5.1).
pub const PING: &str = "Ping";
/// The client's close of a server `Ping`, `(f64, f64)`; it needs no answer (OBSERVED).
pub const FINISH_PING: &str = "FinishPing";
/// Field 4 of `Ping` and `FinishPing`, and of the client's telemetry events (OBSERVED). The value
/// S7 showed: exe-103-457 has no `Ping` (only S7 shows the name), and gives `FinishPing` the same
/// 84.
pub(crate) const PING_COMPONENT: u32 = 84;

/// The server's world clock, `(f64 seconds)`, every 60 s on the world service entity (OBSERVED,
/// s7-net-events section 5.2).
pub(crate) const RECEIVE_WORLD_TIME_SYNCHRONIZATION: &str = "ReceiveWorldTimeSynchronization";
/// Field 4 of `ReceiveWorldTimeSynchronization`: 359, the set's component of it.
pub(crate) const WORLD_TIME_COMPONENT: u32 = component(RECEIVE_WORLD_TIME_SYNCHRONIZATION);

/// The client's facing and keys, `(f32 0.0, f32 yaw, int keys, f32 1.0, f32 0.0)`, about every
/// 0.25 s (OBSERVED, s7-net-events section 5.3).
pub const SET_INPUT: &str = "SetInput";
/// How the others see a player's facing, `(quaternion)` (OBSERVED).
pub const SET_ROTATION_LOCAL: &str = "SetRotationLocal";
/// Field 4 of `SetRotationLocal` and `SetVelocity`: 23, the transform component 0x2E, the set's
/// component of both.
pub(crate) const TRANSFORM_COMPONENT_ID: u32 = component(SET_ROTATION_LOCAL);
/// How the others see an entity's velocity, `(vec3f)`, on the transform component; the server
/// moves mobs with it (OBSERVED, docs/research/s7-spawn-and-chat.md section 4.2).
pub const SET_VELOCITY: &str = "SetVelocity";
/// A mob uses the item in one of its ability slots, `(uint slot)`, no field 4: how a mob's attack
/// shows (OBSERVED, s7-spawn-and-chat section 4.2, s7-net-events section 14).
pub(crate) const USE_ITEM_IN_SLOT: &str = "UseItemInSlot";
/// An entity's health after a hit, `(i64)`, on the health component (OBSERVED,
/// docs/research/s8-combat.md section 4.1).
pub const SET_HEALTH_LOCAL: &str = "SetHealthLocal";
/// An entity was hit, `(int, i64 attacker, i64 source, int)`, on the health component (OBSERVED).
pub const DAMAGE_RECEIVED: &str = "DamageReceived";
/// A mob dies, `(uint 2, vec3f facing, f32 1.0, f32 4.0)` (OBSERVED, s8-combat section 5).
pub(crate) const PLAY_DYING_EFFECTS: &str = "PlayDyingEffects";
/// A mob's part came off, `(string attach point, string sound)` (FACT `FUN_1407046d0`; OBSERVED).
pub(crate) const DETACH_PART: &str = "DetachPart";
/// Field 4 of `DetachPart`: 217, the part loss component 0x1B2, the set's component of it.
pub const PARTS_COMPONENT: u32 = component(DETACH_PART);
/// The number over a target, to the attacker, `(i64, i64, i64 amount, int kind)` (OBSERVED).
pub(crate) const QUEUE_COMBAT_TEXT: &str = "QueueCombatText";
/// The damage a dealer did, to the dealer's player, `(i64 target, i64 amount)` (OBSERVED).
pub(crate) const ON_DAMAGE_DEALT: &str = "OnDamageDealt";
/// Sent with every hit on a player, `()` (OBSERVED, docs/research/s8-mob-attacks.md section 4.1).
pub const CANCEL_FISHING: &str = "CancelFishing";
/// A player's bobber floats, `(int64 bobber)`, on the fisher's 0x202 to every player present
/// (FACT `FUN_1406d4640`; OBSERVED on an observer).
pub(crate) const SPAWNED_LURE: &str = "SpawnedLure";
/// A player's reel landed a catch, `(int rarity)`, on 0x202 to its owner, whose client plays the
/// catch's sound by it (FACT `FUN_1406d43e0`).
pub(crate) const SPAWNED_LOOT: &str = "SpawnedLoot";
/// The item RPC of a pole's press, `(bool casting)` in its payload, on 0x200 (FACT
/// `FUN_1406d5cb0`): true at a cast, false at a reel.
pub const SET_CLIENT_CASTING: &str = "SetClientCasting";
/// The pole 0x200's index, which its item RPCs carry: 256, the set's component of
/// [`SET_CLIENT_CASTING`].
pub const POLE_COMPONENT: u32 = component(SET_CLIENT_CASTING);
/// A hit a damage modifier (0x20A) scaled, its effect RPC on its holder, to every client (FACT
/// `FUN_1406f89d0`, mode 3).
pub(crate) const ON_DAMAGE_MODIFIED: &str = "OnDamageModified";
/// A knockback, `(vec3f velocity)` added to the entity's, on the transform component (FACT,
/// `FUN_1408f8d60`; OBSERVED, s8-mob-attacks section 4.1).
pub(crate) const ADD_EXTERNAL_VELOCITY_LOCAL: &str = "AddExternalVelocityLocal";
/// The authority's energy of a player, `(int energy)`, to its owner on the health component
/// (FACT, the sender `FUN_1408c2030`; OBSERVED, docs/research/abilities-icemage.md section 3.4).
pub(crate) const SET_COMBAT_ENERGY_LOCAL: &str = "SetCombatEnergyLocal";
/// The authority's N-Charge of an explorer, `(int ncharge)`, to its owner on the health component
/// (FACT, the sender `FUN_1408c2470`, exe.md §3.1; OBSERVED in the 2026-12 cave captures).
pub(crate) const SET_NCHARGE_LOCAL: &str = "SetNChargeLocal";
/// A fuel pool's change, `(uint type, f32 old, f32 new)`, to every client (FACT, the sender
/// `FUN_1406dc030`; OBSERVED 758 of 758 in the goldens).
pub(crate) const ON_FUEL_CHANGED: &str = "OnFuelChanged";
/// Field 4 of `OnFuelChanged`: 230, the fuel component 0x1CC (OBSERVED 758 of 758; the set gives
/// the event none).
pub(crate) const FUEL_COMPONENT_ID: u32 = 230;
/// The hit window after an effect's hit, `(uint 2)`, on the health component (FACT, the handler
/// `FUN_1408c2380`; OBSERVED, abilities-icemage.md section 3.8).
pub(crate) const SET_HIT_INVINCIBILITY: &str = "SetHitInvincibility";
/// An effect's RPC from the server, `(i64 effect, string rpc, int component index, string
/// payload)`, field 4 the effects component 0x102's index; a refresh is `ResetActivationTime`
/// (the signature FACT, exe-103-457; OBSERVED, abilities-icemage.md section 3.6).
pub(crate) const RECEIVE_EFFECT_RPC: &str = "ReceiveEffectRPC";

// collections (crate::world::content::COLLECTION_KINDS)

/// The client chose a collectable, `(int KCollectionType, string key)`, on the collections
/// component 0x1BC (OBSERVED: kinds 2 mount, 5 magrider, 7 wings with their `collections/` keys,
/// docs/research/s7-net-events.md section 8); kind 0 puts a style on, its key the style's name
/// (FACT, `FUN_14064e1e0`).
pub const EQUIP: &str = "Equip";
/// The client took a collectable off, `(int KCollectionType, string key)`, on 0x1BC (FACT, the
/// component's net events); for kind 0, a style.
pub(crate) const UNEQUIP: &str = "Unequip";
/// The client starred or unstarred a collectable, `(int KCollectionType, string key, bool)`, on
/// 0x1BC (FACT, `FUN_140650d60`).
pub(crate) const SET_FAVORITE: &str = "SetFavorite";
/// The Titles window's requests on the titles component 0x80A (FACT, the senders
/// `FUN_1401654c0`, `FUN_1401661f0`, and the window's `FUN_1401c3350`, `FUN_1401c3520`):
/// `EquipTitle (string id, int location)` and `UnequipTitle (string id, int location)`, 1 a
/// prefix and 2 a suffix; its `SetFavorite (string id, bool)` and `SetSeen (string id)`.
pub(crate) const EQUIP_TITLE: &str = "EquipTitle";
/// See [`EQUIP_TITLE`].
pub(crate) const UNEQUIP_TITLE: &str = "UnequipTitle";
/// See [`EQUIP_TITLE`].
pub(crate) const SET_SEEN: &str = "SetSeen";
/// Field 4 of the Titles window's events: 1029, 0x80A's index, the component each sender finds by
/// index 0x405 and sends through (FACT); the set gives them none. It tells the titles'
/// `SetFavorite` from 0x1BC's.
pub(crate) const TITLES_COMPONENT_ID: u32 = 1029;
/// The name colour the player prefers, `(int KPlayerTitleColorType)`, -1 the default (FACT,
/// `FUN_140491960`, from the Titles window's colour box).
pub(crate) const SET_PREFERRED_NAME_COLOR_TYPE: &str = "SetPreferredNameColorType";
/// The client traded two favourites' places, `(int KCollectionType, string key, string key)`, on
/// 0x1BC (FACT, `FUN_1406511a0`).
pub(crate) const SWAP_FAVORITE_POSITIONS: &str = "SwapFavoritePositions";
/// The server's answer to a swap of a key that is no favourite, `(int KCollectionType)`, on 0x1BC
/// (FACT, `FUN_140651020`).
pub(crate) const ON_SWAP_FAVORITE_FAIL: &str = "OnSwapFavoriteFail";
/// A style put on, `(string name)`, on the styles component 0x1B6 (FACT, `FUN_1406cdbb0`).
pub(crate) const EQUIP_APPEARANCE_SERVER: &str = "EquipAppearanceServer";
/// A style taken off, `(string name)`, on 0x1B6 (FACT, `FUN_1406ce460`: the client sends it for
/// the collections window's removal of a style).
pub(crate) const UNEQUIP_APPEARANCE_SERVER: &str = "UnequipAppearanceServer";
/// A pet look put on the ally, `(string key)`, on 0x1B6 (FACT, `FUN_1406cdcf0` writes the active
/// class's f1; the collections window sends it for an owned pet, `FUN_140195120`).
pub(crate) const EQUIP_PET_APPEARANCE: &str = "EquipPetAppearance";
/// The pet look taken off, `()`, on 0x1B6 (FACT, as [`EQUIP_PET_APPEARANCE`]: f1 "").
pub(crate) const UNEQUIP_PET_APPEARANCE: &str = "UnequipPetAppearance";
/// A geode companion look put on, `(string key)`, on 0x1B6 (FACT, `FUN_1406ce720` writes the
/// active class's f2; sent for an owned companion, `FUN_140195120`).
pub(crate) const EQUIP_GEODE_COMPANION_APPEARANCE: &str = "EquipGeodeCompanionAppearance";
/// The geode companion look taken off, `()`, on 0x1B6 (FACT: f2 "").
pub(crate) const UNEQUIP_GEODE_COMPANION_APPEARANCE: &str = "UnequipGeodeCompanionAppearance";
/// A costume or a secondary skin put on, `(string name)`, on the costume component 0x1AC (FACT,
/// `FUN_140728aa0` sends it from the client).
pub(crate) const EQUIP_SKIN: &str = "EquipSkin";
/// A costume or a secondary skin taken off, `(string name)`, on 0x1AC (FACT, the component's net
/// events).
pub(crate) const UNEQUIP_SKIN: &str = "UnequipSkin";

// loot (libretrv_world::loot)

/// The client loots, `(i64 cube)`, without field 4: the cube of that entity, or with 0 every cube
/// within reach (FACT, `FUN_1408ce690`; OBSERVED in S1, docs/research/gear-inventory.md section
/// 5.3).
pub const LOOT: &str = "Loot";
/// The client's loot-all rarity, `(int rarity)`: `Loot (0)` takes gear only from it up, and the
/// player's own section field 28 keeps it (FACT, `FUN_1408d0b30`).
pub(crate) const SET_MIN_LOOT_ALL_RARITY: &str = "SetMinLootAllRarity";

// the Shadow Tower's stations (crate::tower)

/// The tower window's OPEN, `(vec3i cell, int floor set, int difficulty)` from the client (FACT,
/// its sender `FUN_14072c6d0`; the order INFERRED from the packer, U3).
pub const OPEN_PORTAL: &str = "OpenPortal";
/// Its field 4: 317, the portal notice 0x27A.
pub const OPEN_PORTAL_COMPONENT: u32 = component(OPEN_PORTAL);
/// A club garden plant's interactive asked of, `(int64 interactive)` on the own 0x3A0 (FACT, the
/// set's signature; the sender `FUN_14013d490`): its record made or rolled
/// (libretrv_world::club_garden).
pub(crate) const TOUCH_GARDENING: &str = "TouchGardening";
/// Its field 4: 464, the own 0x3A0.
pub(crate) const TOUCH_GARDENING_COMPONENT: u32 = component(TOUCH_GARDENING);
/// The client's use of a block, `(vec3i cell)`, without field 4: at a station the client opens
/// its tower window itself (FACT, `FUN_1408cf860`).
pub(crate) const INTERACT_WITH_BLOCK: &str = "InteractWithBlock";
/// A floor's clear, `(int floor − 1, int difficulty, f32 seconds, list[int])`, on the own player
/// (OBSERVED 103-463 capture, 6 of 6; FACT, the 0x272 handler `FUN_14029fa30` names
/// it beside `$ShadowTower_BossDefeated`).
pub(crate) const ON_FLOOR_SET_COMPLETED: &str = "OnFloorSetCompleted";
/// Its field 4: 313, the Shadow Tower record 0x272 (OBSERVED).
pub(crate) const FLOOR_SET_COMPLETED_COMPONENT: u32 = component(ON_FLOOR_SET_COMPLETED);

/// A quest's end, `(vec3f)` where its rewards are: the client plays the completion's sound and a
/// particle there for its players inside the quest's region (FACT, QuestController client slots
/// 21, 28 and 26, `FUN_1403c7180`; libretrv_world::skulls).
pub(crate) const QUEST_REWARDS_GRANTED: &str = "QuestRewardsGranted";
/// Its field 4: 96, the quest controller 0xC0 (OBSERVED, S1 and boom; the set gives the event no
/// component, FACT).
pub(crate) const QUEST_CONTROLLER_COMPONENT: u32 = 96;

// class levels and experience (libretrv_world::progress)

/// Experience a player's active class gained, `(int amount)`, on the class progression 0x14: the
/// client shows "+n XP" (FACT, `FUN_14021bf00`; OBSERVED on the killer in S1's kill frames,
/// docs/research/s8-combat.md section 4).
pub(crate) const GRANT_EXPERIENCE: &str = "GrantExperience";
/// A player's class went up a level, `(int level, uint prestige)`, on the class progression: every
/// client plays the level-up particles from level 2 on (FACT, `FUN_14021b220`; OBSERVED on other
/// players in S1, docs/research/s7-net-events.md section 4).
pub(crate) const APPLY_LEVEL_UP_EFFECTS: &str = "ApplyLevelUpEffects";
/// Field 4 of both: 10, the class progression 0x14, the set's component of them.
pub(crate) const CLASS_PROGRESS_COMPONENT: u32 = component(GRANT_EXPERIENCE);
/// Field 4 of the TRV mastery's `GrantExperience (int points, int source, int detail, string
/// name)` and `ApplyLevelUpEffects (int level, uint 0)`: 226, the registry index of the mastery
/// 0x1C4 (FACT: its client class takes both, `FUN_14025f9a0`, the four parameters read by
/// `FUN_14013e2d0`; OBSERVED: the official server's mastery grants and level ups carried 226, the
/// geode track's 432, in the goldens).
pub(crate) const MASTERY_COMPONENT: u32 = 226;
/// The Geode mastery's (0x360) registry index, 432, its grants' and level ups' field 4 (FACT
/// components.md; OBSERVED on its grants).
pub(crate) const GEODE_MASTERY_COMPONENT: u32 = 432;

// a player's death and respawn (docs/research/ps4-stub.md section 4)

/// A player's death begins, `()`, on the health component: first in the PS4 server stub's death
/// capture (INFERRED for PC; the name and its component FACT).
pub(crate) const ON_DEATH_SAVE: &str = "OnDeathSave";
/// A player died, `()`, no field 4: the own client turns its respawn keys on (FACT, slot 0x208 of
/// the player entity's vtable, `FUN_140491270`, `FUN_140241510`).
pub(crate) const ON_PLAYER_DEATH: &str = "OnPlayerDeath";
/// A dead player lives again, `()`, no field 4: every client puts the player's death effects
/// away, and the own client its death screen and respawn keys (FACT, slot 0x210, `FUN_1404912e0`,
/// `FUN_1402416f0`).
pub(crate) const ON_PLAYER_RESURRECT: &str = "OnPlayerResurrect";
/// The client asks to respawn, `()`: its death screen's key sends it once the respawn gate 0x36 is
/// open (FACT, `FUN_140241930`, the gate `FUN_140741390`, the sender `FUN_140492400`).
pub const REQUEST_IMMEDIATE_RESPAWN: &str = "RequestImmediateRespawn";
/// The client asks to end one of its player's effects, `(i64 effect)`: a click on its icon, sent
/// at most every 0.2 s (FACT `FUN_1406c0dd0`).
pub(crate) const USER_REQUEST_REMOVE_EFFECT: &str = "UserRequestRemoveEffect";
/// An item RPC from the client, `(i64 item, string rpc, int component, i64 counter, string
/// payload)`, field 4 the container of the item (OBSERVED, s7-net-events section 9.1).
///
/// trvd checks neither the component nor field 4, and sends field 4 as S7 showed it.
pub const RECEIVE_ITEM_RPC_FROM_CLIENT: &str = "ReceiveItemRPCFromClient";
/// The item RPC of a shot: `(vec3f origin, vec3f direction[, int])` in its payload (OBSERVED,
/// s8-combat section 3.4).
pub(crate) const SET_PROJECTILE_ORIGIN: &str = "SetProjectileOrigin";
/// The item RPC of a block placed, `(vec3 block, vec3, int, int)` in its payload, on the item's
/// placement component (OBSERVED, s7-net-events section 9.1; FACT layout,
/// docs/research/wire-decode-server-features.md section 1.1).
pub(crate) const SET_PLACEMENT: &str = "SetPlacement";
/// The item RPC of blocks hit by the block tool, `(list[vec3])` in its payload (OBSERVED).
pub(crate) const DAMAGE_BLOCKS: &str = "DamageBlocks";
/// The item RPC of a block the block tool took away, `(vec3)` in its payload (OBSERVED).
pub(crate) const CONFIRM_BLOCK_DESTRUCTION: &str = "ConfirmBlockDestruction";
/// The item RPC of the block the block tool aims at, `(vec3)` in its payload; no answer
/// (OBSERVED).
pub(crate) const SET_TARGET: &str = "SetTarget";
/// The reviver 0x182's index, on which its `SetTarget (int64 tombstone)` and `Cancel` come (FACT
/// `FUN_140736a20`, `FUN_140736aa0`; `ability_reviver`).
pub(crate) const REVIVER_COMPONENT: i64 = 193;
/// The item RPC that drops the stored target, `()`, on the block tool's 0x8A and the class
/// beams' 0x36A; no answer (FACT: two senders, `FUN_1405f7460` and `FUN_14075e930`; OBSERVED
/// on 0x8A, na 68 and aw 30).
pub(crate) const CLEAR_TARGET: &str = "ClearTarget";
/// The item RPC of a summon's aim, `(vec3f horizontal direction, vec3f target point)` in its
/// payload, on 0x16E (FACT, its handler `FUN_14079efd0`; OBSERVED 56 for the ice mage's 28
/// icicledrops, docs/research/abilities-icemage.md section 3.3).
pub(crate) const SET_DIRECTION: &str = "SetDirection";
/// The blink 0xE6's index, on which its `SetDirection (vec3f direction)` comes, one vector where a
/// summon's has two (FACT `FUN_1407a4550`).
pub(crate) const BLINK_COMPONENT: i64 = 115;
/// The item RPC of a throw, `(vec3f aim)` in its payload, on 0x72, field 4 the container (OBSERVED,
/// s7-net-events section 9.1; FACT `FUN_1407aaa60`).
pub(crate) const SET_AIM_DIRECTION_AND_FIRE: &str = "SetAimDirectionAndFire";
/// The item RPC the others get of a launcher's shot, `(vec3f aim)` in its payload, on 0x222, whose
/// index [`LAUNCHER_COMPONENT`] is (FACT `FUN_14065a870`; OBSERVED, docs/research/strikes.md
/// section 7).
pub(crate) const SET_AIM_DIRECTION: &str = "SetAimDirection";
/// The item RPCs of a leap, on 0x78: `(vec3f target, vec3f start)` that its copy faces and leaves
/// from, and `(vec3f velocity)` it jumps at (FACT `FUN_14075cb10`, `FUN_14075c980`).
pub(crate) const SET_POSITION_TARGET: &str = "SetPositionTarget";
/// See [`SET_POSITION_TARGET`].
pub(crate) const SET_LEAP_VELOCITY: &str = "SetLeapVelocity";
/// The leap 0x78's index, which its item RPCs carry: 60, the set's component of both.
pub(crate) const LEAP_COMPONENT: u32 = component(SET_LEAP_VELOCITY);
/// The ability slots 0x16's index, 0x16 ÷ 2: field 4 of a mob's item RPCs (`protocol::leap_aim`).
pub(crate) const MOB_SLOTS_COMPONENT_ID: u32 = 11;
/// The item RPC of a picker's use, `(int slot)` in its payload, on 0x144, whose index
/// [`PICKER_COMPONENT`] is (FACT `FUN_1406e57e0`; OBSERVED, docs/research/s8-combat.md section 3.3).
pub(crate) const VERIFY_SLOT: &str = "VerifySlot";
/// The picker 0x144's index, which `VerifySlot` carries (OBSERVED).
pub(crate) const PICKER_COMPONENT: i64 = 162;
/// The item RPC of a fuel picker's pick, `(string the tier item's path, "" for none)` in its
/// payload, on 0x1D0, whose index [`FUEL_PICK_COMPONENT`] is, to its owner (FACT `FUN_1406dd2c0`,
/// `FUN_1406dd730`).
pub(crate) const SET_ACTIVE_INTERACTABLE: &str = "SetActiveInteractable";
/// The fuel picker 0x1D0's index.
pub(crate) const FUEL_PICK_COMPONENT: i64 = 232;
/// The launcher 0x222's index, which its item RPCs carry (FACT, its slot table).
pub(crate) const LAUNCHER_COMPONENT: i64 = 273;
/// The charged shooter 0xBE's index, on which its `SetProjectileOrigin` comes (FACT, its slot 8
/// returns 0x5F).
pub(crate) const CHARGED_COMPONENT: i64 = 95;
/// The item RPC of a familiar breath's press, `(vec3f origin, vec3f direction)` in its payload, on
/// 0x198, whose index [`BREATH_COMPONENT`] is (FACT `FUN_140658dc0`, `FUN_140658c50`; the schema
/// lists one vec3f, an extraction gap).
pub(crate) const SET_PROJECTILE_ORIGIN_AND_FIRE: &str = "SetProjectileOriginAndFire";
/// The familiar breath 0x198's index (FACT).
pub(crate) const BREATH_COMPONENT: i64 = 204;
/// The fan 0x2FC's index, on which its `SetProjectileOrigin` comes (FACT `FUN_140697970`; OBSERVED
/// 21 of 21).
pub(crate) const FAN_COMPONENT: i64 = 382;
/// The multishot shooter 0x7E0's index, on which its `SetProjectileOrigin` comes (FACT, its slot
/// 8 returns 0x3F0).
pub(crate) const MULTISHOT_COMPONENT: i64 = 1008;
/// The item the player removes blocks with: its interaction carries `DamageBlocks`,
/// `ConfirmBlockDestruction` and `SetTarget` (OBSERVED, s7-net-events section 7.1).
pub const DELETE_BLOCK_ITEM: &str = "ability_delete_block";

/// The quick-slot mode, `(int mode)`: 1 when the player enters build mode, 0 when it leaves
/// (`KQuickSlotMode`: 0 Adventure, 1 Build, 2 PVP, 3 Discovery; OBSERVED, s7-net-events section 10).
pub const SET_MODE: &str = "SetMode";

/// The fixture quick slot, `(int slot)` on the quick-slot component 0x5E (FACT, its handler
/// `FUN_140789220` and `FUN_140789360`): the authority, with no fixture slot held, makes the
/// inventory slot the fixture quick slot (f6) and the selected slot (f4) and switches to build
/// mode; -1 empties both. The official server calls it itself after `StartPlacement`
/// (`FUN_14067c9c0`) and when the fixture is placed or taken away (`FUN_14067ab20`).
pub const SET_FIXTURE_QUICK_SLOT_AND_MODE: &str = "SetFixtureQuickSlotAndMode";

/// A jump, `(i64 jump counter)`, no field 4, sent with a `DisableWingsMovement` and relayed to
/// the others under the same names (OBSERVED, s7-net-events section 6).
pub const BEGIN_JUMP_WITH_ID: &str = "BeginJumpWithId";
/// The end of a jump, `(i64 jump counter)`, no field 4 (OBSERVED).
pub const END_JUMP_WITH_ID: &str = "EndJumpWithId";
/// Gliding ends (and every jump starts with it), `()` (OBSERVED).
pub const DISABLE_WINGS_MOVEMENT: &str = "DisableWingsMovement";
/// Gliding starts, `()` (OBSERVED).
pub const ENABLE_WINGS_MOVEMENT: &str = "EnableWingsMovement";
/// Field 4 of the two wing events: component 0x24C, the set's component of both.
pub(crate) const WINGS_COMPONENT: u32 = component(DISABLE_WINGS_MOVEMENT);

/// Mounting and dismounting a conveyance, `(uint 2 or 0, int slot)` (OBSERVED, s7-net-events
/// section 8).
pub const SET_CLIENT_MOUNTED: &str = "SetClientMounted";
/// Hiding or showing the held equipment, `(int 0, uint 2 or 0, int reason)` (OBSERVED).
pub const HIDE_EQUIPMENT_SLOT: &str = "HideEquipmentSlot";
/// `EquipItem (int global slot)`: the player chose the item in that inventory slot; the authority
/// binds it in the equipment component 0x84 (FACT, `FUN_1407c13f0`).
pub(crate) const EQUIP_ITEM: &str = "EquipItem";
/// `UnequipItem (int global slot)`: the player takes the piece in that slot off where it is; the
/// authority unbinds it (FACT, `FUN_1407c37f0`).
pub(crate) const UNEQUIP_ITEM: &str = "UnequipItem";
/// `UnequipAndRemove (int global slot)`: the player takes the piece in that slot off into its
/// bag (FACT, `FUN_1407c33e0`).
pub(crate) const UNEQUIP_AND_REMOVE: &str = "UnequipAndRemove";
/// A cooldown ended, `(string path, string vfx, string sound)`: the ready VFX and sound, empty
/// for the conveyances (OBSERVED, s7-net-events section 8; docs/research/abilities-icemage.md
/// section 3.5).
pub const COOLDOWN_COMPLETE: &str = "CooldownComplete";
/// Field 4 of `CooldownComplete`: the cooldown component 0x112. The value S7 showed: the set gives
/// the event no component, although 0x112's slot 21 handles it (FACT, `FUN_14065c810`;
/// abilities-icemage.md section 1.1).
pub(crate) const COOLDOWN_COMPONENT_ID: u32 = 137;
/// Field 4 of `ReceiveEffectRPC`: the effects component 0x102's index, 129. The set gives the
/// event no component, so this is the value the official server sent (OBSERVED: every
/// `ReceiveEffectRPC` on the ice mage's hub-world connection; abilities-icemage.md section 3.6).
pub(crate) const EFFECTS_COMPONENT_ID: u32 = 129;
/// A find told to the finder's own client, `(string particles, string sound, string text)`
/// (OBSERVED: c1's and hub-world's Chaos Chest and Astral Echoes drops).
pub(crate) const APPLY_EFFECTS: &str = "ApplyEffects";
/// Field 4 of `ApplyEffects`: the effect application component 0x31E's index, 399, whose
/// handler it is (FACT, `FUN_140145540`); the set has no such event, so this is the value the
/// official server sent (OBSERVED).
pub(crate) const APPLY_EFFECTS_COMPONENT_ID: u32 = 399;

/// The client begins an interaction, `(i64 subject, i64 counter, string path)`, no field 4
/// (OBSERVED, s7-net-events section 7).
pub const BEGIN_OR_QUEUE_INTERACTION: &str = "BeginOrQueueInteraction";
/// The client ends a held interaction, `(i64 counter, string path)`, no field 4 (OBSERVED).
pub const END_OR_QUEUE_INTERACTION: &str = "EndOrQueueInteraction";
/// What the others see of an interaction's begin, `(i64 subject)`, no field 4 (OBSERVED).
pub const BEGIN_INTERACTION: &str = "BeginInteraction";
/// What the others see of an interaction's end, `()`, no field 4 (OBSERVED).
pub const END_INTERACTION: &str = "EndInteraction";
/// The server ends an interaction, `(i64 counter)`, no field 4 (OBSERVED).
pub const CANCEL_INTERACTION_RPC: &str = "CancelInteractionRPC";
/// The server moves the player, `(vec3f position, f32 0.0)`, no field 4 (OBSERVED, s7-net-events
/// section 7.3).
pub const TELEPORT_TO: &str = "TeleportTo";
/// The client's confirmation of a `TeleportTo`, `(vec3f position)`, no field 4 (OBSERVED).
pub const FINISH_TELEPORT: &str = "FinishTeleport";

/// The claim's effect on a plot, `()` (OBSERVED, every claim of the goldens; FACT
/// `FUN_140756b00`, docs/research/wire-decode-server-features.md section 2).
pub(crate) const PLAY_CLAIM_EFFECT: &str = "PlayClaimEffect";
/// A plot's lights on or off, `(uint)`, true 2 and false 0 (OBSERVED; FACT `FUN_140756dd0`).
pub(crate) const SET_LIGHTING_ENABLED: &str = "SetLightingEnabled";
/// A step of a plot's lights, `(uint on, int chunk)`, true 2 and false 0 (OBSERVED; FACT
/// `FUN_140756cf0`).
pub(crate) const UPDATE_LIGHTING: &str = "UpdateLighting";
/// Field 4 of the plot's three events: 73, the cornerstone component 0x92, the set's component of
/// each.
pub(crate) const PLOT_COMPONENT_ID: u32 = component(PLAY_CLAIM_EFFECT);

/// The cornerstone window's rename of a slot, `(int slot, string name)` (FACT, `FUN_140756200`).
pub(crate) const SET_CORNERSTONE_NAME: &str = "SetCornerstoneName";
/// The cornerstone window's choice of a slot, `(uint slot)`; the client clears its own 0x96 f4
/// (it may switch) before it sends it (FACT, `FUN_140756340`).
pub(crate) const SET_CURRENT_SLOT: &str = "SetCurrentSlot";
/// A slot cleared from the cornerstone window or `/clearcornerstone`, `(int slot)` (FACT,
/// `FUN_140755f40`).
pub(crate) const CLEAR_CORNERSTONE: &str = "ClearCornerstone";
/// The damage setting from the options or `/cornerstonedamageable`, `(bool)` (FACT,
/// `FUN_14023f310`).
pub(crate) const SET_CAN_DAMAGE: &str = "SetCanDamage";
/// The four slot events of the own 0x96 (`crate::world::game`). The set gives them no component
/// and no golden holds one, so they are known by name alone.
pub(crate) const CORNERSTONE_EVENTS: [&str; 4] = [
    SET_CORNERSTONE_NAME,
    SET_CURRENT_SLOT,
    CLEAR_CORNERSTONE,
    SET_CAN_DAMAGE,
];

/// A cornerstone slot event, read ([`slot_event`]). Slots count from 0, as 0x96 f1's keys and f2
/// do (INFERRED).
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum SlotEvent {
    /// `SetCornerstoneName`: the slot and its new name, which a player chose.
    Rename(i64, String),
    /// `SetCurrentSlot`.
    Select(i64),
    /// `ClearCornerstone`.
    Clear(i64),
    /// `SetCanDamage`.
    Damageable(bool),
}

/// The slot event `name` with `params`, in the forms of [`CORNERSTONE_EVENTS`]; a bool is any
/// unsigned value, true when it is not 0. `None` for any other name or layout, and for a name
/// that is not UTF-8.
#[must_use]
pub(crate) fn slot_event(name: &str, params: &[Param]) -> Option<SlotEvent> {
    match (name, params) {
        (SET_CORNERSTONE_NAME, [slot, Param::Text(text)]) => {
            let text = std::str::from_utf8(text.expose()).ok()?;
            Some(SlotEvent::Rename(slot.as_i64()?, text.to_owned()))
        }
        (SET_CURRENT_SLOT, [slot]) => Some(SlotEvent::Select(slot.as_i64()?)),
        (CLEAR_CORNERSTONE, [slot]) => Some(SlotEvent::Clear(slot.as_i64()?)),
        (SET_CAN_DAMAGE, [on]) => Some(SlotEvent::Damageable(on.as_i64()? != 0)),
        _ => None,
    }
}

/// The club component 0x188's index, 196, field 4 of the club window's events (FACT, their
/// sender `FUN_14064a130`; the set gives most of them no component, and `Invite` and `Leave` are
/// other components' names too).
pub const CLUB_COMPONENT_ID: u32 = (crate::protocol::clubs::CLUB_COMPONENT / 2) as u32;
/// The Club Card component 0x19E's index, 207, field 4 of the card's [`CONSUME`]
/// `(string name, i64, i64)`, which the card's name prompt sends through the item RPC path
/// (FACT, `FUN_1402306c0`, `FUN_1402308f0`; the wrapping INFERRED).
pub const CLUB_CARD_COMPONENT_ID: u32 = (CLUB_CARD_COMPONENT / 2) as u32;
/// The broadcast item component 0x1F0's index, 248, field 4 of a phone's use (FACT, the set's
/// `BroadcastMessage`, `BroadcastForFriend`, `BroadcastForClub` and `BroadcastPVPPortal`).
pub const BROADCAST_COMPONENT_ID: u32 = (BROADCAST_COMPONENT / 2) as u32;
/// `(string text)` on a phone's 0x1F0: a Proclaim-a-Phone's line.
pub const BROADCAST_MESSAGE: &str = "BroadcastMessage";
/// `(int64 friend)` on a phone's 0x1F0: a friend phone's friend.
pub const BROADCAST_FOR_FRIEND: &str = "BroadcastForFriend";
/// `()` on a Club Phone's 0x1F0.
pub const BROADCAST_FOR_CLUB: &str = "BroadcastForClub";
/// `()` on a PvP-a-Phone's 0x1F0.
pub const BROADCAST_PVP_PORTAL: &str = "BroadcastPVPPortal";
/// The terraformer component 0x152's index, 169, field 3 of its item RPCs (FACT; OBSERVED 2).
pub const TERRAFORMER_COMPONENT_ID: u32 = (TERRAFORMER_COMPONENT / 2) as u32;
/// `(uint zone key)`: the zone a terraformer's player picked, sent once its camera arrived, in
/// `ReceiveItemRPCFromClient`'s wrapping (FACT, `FUN_1407a5740`; OBSERVED 2).
pub const SET_ZONE_ID: &str = "SetZoneId";
/// `()`: the terraform's countdown ended (FACT, `FUN_14029d6f0`; OBSERVED 2).
pub const START_ZONE_CHANGE: &str = "StartZoneChange";
/// The server's `()` that ends the client's terraform mode (OBSERVED 2, the first answer to
/// [`START_ZONE_CHANGE`]; INFERRED its meaning); the client sends it itself on a No. Also the
/// client's No to `$EffectConsumable_Confirm`, on a consumable's 0x31C ([`SPAWN_EFFECTS`]).
pub const CANCEL: &str = "Cancel";
/// `()`: the client's Yes to `$EffectConsumable_Confirm`, the question it asks before a use
/// that replaces a held effect (FACT, 103-475 `0x140142e40`; INFERRED the item RPC wrapping, as
/// the terraformer's on its item component).
pub const SPAWN_EFFECTS: &str = "SpawnEffects";
/// The Name Change Card's component, 0xFA (FACT, `item/namechanger`'s; protocol-map
/// components.md: it handles `ResetName`, `OnNameChangeReponse`, `OnConsumedItem`).
pub const NAME_CHANGER_COMPONENT: u64 = 0xFA;
/// [`NAME_CHANGER_COMPONENT`]'s index, 125, field 4 of its events (FACT, the set's
/// `OnConsumedItem`).
pub const NAME_CHANGER_COMPONENT_ID: u32 = (NAME_CHANGER_COMPONENT / 2) as u32;
/// The Club Rename Tag's component, 0x2EC (FACT, `item/clubrenamer`'s; it handles `ResetName` and
/// `OnNameChangeReponse`).
pub const CLUB_RENAMER_COMPONENT: u64 = 0x2EC;
/// [`CLUB_RENAMER_COMPONENT`]'s index, 374 (FACT, components.md).
pub const CLUB_RENAMER_COMPONENT_ID: u32 = (CLUB_RENAMER_COMPONENT / 2) as u32;
/// `(string name)` on a Name Change Card's 0xFA, the name its window took (FACT, the sender
/// `FUN_1406fc7e0`); `(i64 club, string name)` on a Club Rename Tag's 0x2EC (FACT,
/// `FUN_140231210`).
pub const RESET_NAME: &str = "ResetName";
/// The server's answer to [`RESET_NAME`] (sic): `(string text)` on the card's 0xFA, a refusal the
/// client shows in a dialog over the window it keeps open (FACT `FUN_1406fc650`,
/// `FUN_140261260`); `(int code)` on the tag's 0x2EC, 0x1D `$ClubRename_Success`, 0x1F
/// `$ClubRename_NameTaken`, 0x20 `$ClubRename_BadName`, else `$ClubRename_Failure` (FACT
/// `FUN_140231100`).
pub const ON_NAME_CHANGE_RESPONSE: &str = "OnNameChangeReponse";
/// [`ON_NAME_CHANGE_RESPONSE`]'s code for a club renamed with the tag (FACT `FUN_140231100`).
pub const CLUB_RENAMED: i32 = 0x1D;
/// ... for a name another club holds.
pub const CLUB_RENAME_NAME_TAKEN: i32 = 0x1F;
/// ... for a name the club rules refuse.
pub const CLUB_RENAME_BAD_NAME: i32 = 0x20;
/// ... for anything else, `$ClubRename_Failure` (any other code; 0x1E ours).
pub const CLUB_RENAME_FAILED: i32 = 0x1E;
/// `()` on a Name Change Card's 0xFA, the rename done: the client closes the window and leaves the
/// world to log in again under the new name (FACT `FUN_1406fc650`, `FUN_140261160`:
/// `$NameChangeInstructions`, "Changing your name will require you to leave this world and be
/// reconnected").
pub const ON_CONSUMED_ITEM: &str = "OnConsumedItem";
/// `(i64 club)`: the club put last in the player's order; the invite prompt's accept sends it
/// after `CLUB_INVITE_ACCEPT` (FACT, `FUN_140233ca0`).
pub(crate) const ADD_TO_DISPLAY_PRIORITY_LIST: &str = "AddToDisplayPriorityList";
/// `(i64 club)`: the club moved one place up in the player's order.
pub(crate) const INCREASE_CLUB_DISPLAY_PRIORITY: &str = "IncreaseClubDisplayPriority";
/// `(i64 club, string player)`.
pub(crate) const INVITE: &str = "Invite";
/// `(i64 club, i64 member)`, the member by the account id of the club object's f4 (INFERRED).
pub(crate) const KICK_MEMBER: &str = "KickMember";
/// `(i64 club)`.
pub(crate) const LEAVE: &str = "Leave";
/// `(i64 club)`, after the client's own `$Club_DisbandConfirm`.
pub(crate) const DISBAND: &str = "Disband";
/// `(i64 club, string name)`, sent for the Master alone (FACT, `FUN_14022ca20`).
pub(crate) const RENAME: &str = "Rename";
/// `(i64 club, string)`: the club made primary, 0 for none (`/club removeprimary`); the string is
/// UNKNOWN and not read.
pub(crate) const MAKE_PRIMARY_BY_ID: &str = "MakePrimaryById";
/// `(i64 club, i64 member, int rank)`, the new rank (INFERRED).
pub(crate) const PROMOTE_MEMBER: &str = "PromoteMember";
/// `(i64 club, i64 member, int rank)`, the new rank (INFERRED).
pub(crate) const DEMOTE_MEMBER: &str = "DemoteMember";
/// `(i64 club, string message)`.
pub(crate) const SET_MOTD: &str = "SetMOTD";
/// `(i64 club, bool)`.
pub(crate) const SET_JOIN_CHAT: &str = "SetJoinChat";
/// `(i64 club, int rank, int permission, bool)`, the permission grid's box.
pub(crate) const SET_RANK_PERMISSION: &str = "SetRankPermission";
/// `(i64 club, int rank)`: the rank's default permissions again.
pub(crate) const RESET_RANK_PERMISSION: &str = "ResetRankPermission";
/// `(i64 club, uint zone, int mask, string level)`: `/zonerestrict` on the zone at the player's feet,
/// the mask the client's own word for the level gives (FACT `FUN_14022d220`: `member` 0x40,
/// `architect` 0x01, `officer` 0x80, `nobody` 0x80000000); the answer repeats the level's word
/// (OBSERVED 2, its length).
pub(crate) const RESTRICT_ZONE: &str = "RestrictZone";
/// `(i64 club, uint zone, bool)`: `/club setzonedamageable` on the zone at the player's feet (FACT
/// `FUN_140484da0`, `FUN_14022eb80`).
pub(crate) const SET_ZONE_DAMAGEABLE: &str = "SetZoneDamageable";
/// `(i64 club, uint zone, int type)`: `/club setzonerestricttype` on the zone at the player's feet,
/// type 0 ByAccount and 1 ByRank (FACT `FUN_140485100`, `FUN_14022ef20`, the names `FUN_1405a1d30`).
pub(crate) const SET_ZONE_RESTRICT_TYPE: &str = "SetZoneRestrictType";
/// `(i64 club, uint zone, i64 account, int level)`: `/club setzonerestrictplayer <member> <level>`
/// on the zone at the player's feet, the account the club's member of that name (0 for none), level
/// 0 Modify and 1 None (FACT `FUN_140484f40`, `FUN_14022ed00`, `FUN_140590ea0`, the names
/// `FUN_1405a1b30`).
pub(crate) const SET_ZONE_RESTRICT_PLAYER: &str = "SetZoneRestrictPlayer";
/// `(i64 club, uint on)`: the club window's fixture auto-pay box (OBSERVED 1, `uint 2` from the
/// grid's box, as `SetRankPermission`'s grant).
pub(crate) const SET_FIXTURE_AUTO_PAY_ENABLED: &str = "SetFixtureAutoPayEnabled";
/// `(i64 club, bool allowed)`: `/club portalsoptin` (true) and `/club portalsoptout` (false), the
/// latter after the client's own `$CmdClub_PortalsOptOut_Confirmation` (FACT the signature and the
/// texts; INFERRED which way the bool goes, from the name).
pub(crate) const SET_ALLOW_IN_CLUB_HQ: &str = "SetAllowInClubHQ";
/// `(i64 club)`: `/club getportalsoptout`, answered `$CmdClub_GetPortalOptOut_Allow` or
/// `_NotAllow` (FACT the signature and the texts; INFERRED the pairing).
pub(crate) const REQUEST_CLUB_HQ_OPT_OUT_STATUS: &str = "RequestClubHQOptOutStatus";
/// `(i64 club, string text)`: `/club setworldtextid`, the text the client's own prompt
/// (`$Club_SetWorldTextIDPrompt`) took (FACT the sender `FUN_14023c7f0` in 103-475, the prompt and
/// the command; INFERRED the club, as every club window event's first).
pub(crate) const SET_WORLD_TEXT_ID: &str = "SetWorldTextId";
/// The club window's events trvd serves (`club_event`).
pub const CLUB_EVENTS: [&str; 22] = [
    ADD_TO_DISPLAY_PRIORITY_LIST,
    INCREASE_CLUB_DISPLAY_PRIORITY,
    INVITE,
    KICK_MEMBER,
    LEAVE,
    DISBAND,
    RENAME,
    MAKE_PRIMARY_BY_ID,
    PROMOTE_MEMBER,
    DEMOTE_MEMBER,
    SET_MOTD,
    SET_JOIN_CHAT,
    SET_RANK_PERMISSION,
    RESET_RANK_PERMISSION,
    RESTRICT_ZONE,
    SET_ZONE_DAMAGEABLE,
    SET_ZONE_RESTRICT_TYPE,
    SET_ZONE_RESTRICT_PLAYER,
    SET_FIXTURE_AUTO_PAY_ENABLED,
    SET_ALLOW_IN_CLUB_HQ,
    REQUEST_CLUB_HQ_OPT_OUT_STATUS,
    SET_WORLD_TEXT_ID,
];
/// The club window's events trvd does not serve, each noted (terraforming, `/club resetzone` too,
/// FACT `FUN_140483c10`, waits on its form).
pub const CLUB_EVENTS_UNSERVED: [&str; 1] = ["TerraformZone"];

/// A club window event, read ([`club_event`]): the club first, ids as sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ClubEvent {
    /// [`ADD_TO_DISPLAY_PRIORITY_LIST`].
    ShowLast(i64),
    /// [`INCREASE_CLUB_DISPLAY_PRIORITY`].
    ShowEarlier(i64),
    /// [`INVITE`]: the player's name.
    Invite(i64, String),
    /// [`KICK_MEMBER`].
    Kick(i64, i64),
    /// [`LEAVE`].
    Leave(i64),
    /// [`DISBAND`].
    Disband(i64),
    /// [`RENAME`].
    Rename(i64, String),
    /// [`MAKE_PRIMARY_BY_ID`].
    MakePrimary(i64),
    /// [`PROMOTE_MEMBER`]: the member and the new rank.
    Promote(i64, i64, i64),
    /// [`DEMOTE_MEMBER`]: the member and the new rank.
    Demote(i64, i64, i64),
    /// [`SET_MOTD`].
    SetMotd(i64, String),
    /// [`SET_JOIN_CHAT`].
    SetJoinChat(i64, bool),
    /// [`SET_RANK_PERMISSION`]: the rank, the permission and whether it is granted.
    SetRankPermission(i64, i64, i64, bool),
    /// [`RESET_RANK_PERMISSION`]: the rank.
    ResetRankPermission(i64, i64),
    /// [`RESTRICT_ZONE`]: the zone's key and the mask, their 32 bits as sent, and the level's word.
    RestrictZone(i64, u32, u32, String),
    /// [`SET_ZONE_DAMAGEABLE`]: the zone's key and whether it is damageable.
    SetZoneDamageable(i64, u32, bool),
    /// [`SET_ZONE_RESTRICT_TYPE`]: the zone's key and whether it restricts by account (type 0).
    SetZoneRestrictType(i64, u32, bool),
    /// [`SET_ZONE_RESTRICT_PLAYER`]: the zone's key, the account and whether it may build there
    /// (level 0, Modify).
    SetZoneRestrictPlayer(i64, u32, i64, bool),
    /// [`SET_FIXTURE_AUTO_PAY_ENABLED`]: whether the club pays.
    SetFixtureAutoPay(i64, bool),
    /// [`SET_ALLOW_IN_CLUB_HQ`]: whether the club is in the Club HQ portals.
    SetHqAllowed(i64, bool),
    /// [`REQUEST_CLUB_HQ_OPT_OUT_STATUS`].
    HqStatus(i64),
    /// [`SET_WORLD_TEXT_ID`]: the text.
    SetWorldTextId(i64, String),
}

/// The club window event `name` with `params`, in the forms of [`CLUB_EVENTS`]; a bool is any
/// unsigned value, true when it is not 0, and a string UTF-8. `None` for any other name or
/// layout.
#[must_use]
pub(crate) fn club_event(name: &str, params: &[Param]) -> Option<ClubEvent> {
    let text = |param: &Param| Some(std::str::from_utf8(param.as_text()?).ok()?.to_owned());
    let on = |param: &Param| Some(param.as_i64()? != 0);
    // A `uint` or an `int` as its 32 bits, whichever sign it came with.
    let bits = |param: &Param| Some(param.as_i64()? as u32);
    Some(match (name, params) {
        (ADD_TO_DISPLAY_PRIORITY_LIST, [club]) => ClubEvent::ShowLast(club.as_i64()?),
        (INCREASE_CLUB_DISPLAY_PRIORITY, [club]) => ClubEvent::ShowEarlier(club.as_i64()?),
        (INVITE, [club, player]) => ClubEvent::Invite(club.as_i64()?, text(player)?),
        (KICK_MEMBER, [club, member]) => ClubEvent::Kick(club.as_i64()?, member.as_i64()?),
        (LEAVE, [club]) => ClubEvent::Leave(club.as_i64()?),
        (DISBAND, [club]) => ClubEvent::Disband(club.as_i64()?),
        (RENAME, [club, name]) => ClubEvent::Rename(club.as_i64()?, text(name)?),
        (MAKE_PRIMARY_BY_ID, [club, _]) => ClubEvent::MakePrimary(club.as_i64()?),
        (PROMOTE_MEMBER | DEMOTE_MEMBER, [club, member, rank]) => {
            let (club, member, rank) = (club.as_i64()?, member.as_i64()?, rank.as_i64()?);
            if name == PROMOTE_MEMBER {
                ClubEvent::Promote(club, member, rank)
            } else {
                ClubEvent::Demote(club, member, rank)
            }
        }
        (SET_MOTD, [club, motd]) => ClubEvent::SetMotd(club.as_i64()?, text(motd)?),
        (SET_JOIN_CHAT, [club, join]) => ClubEvent::SetJoinChat(club.as_i64()?, on(join)?),
        (SET_RANK_PERMISSION, [club, rank, permission, grant]) => ClubEvent::SetRankPermission(
            club.as_i64()?,
            rank.as_i64()?,
            permission.as_i64()?,
            on(grant)?,
        ),
        (RESET_RANK_PERMISSION, [club, rank]) => {
            ClubEvent::ResetRankPermission(club.as_i64()?, rank.as_i64()?)
        }
        (RESTRICT_ZONE, [club, zone, mask, level]) => {
            let level = text(level)?.trim_end_matches('\0').to_owned();
            ClubEvent::RestrictZone(club.as_i64()?, bits(zone)?, bits(mask)?, level)
        }
        (SET_FIXTURE_AUTO_PAY_ENABLED, [club, pays]) => {
            ClubEvent::SetFixtureAutoPay(club.as_i64()?, on(pays)?)
        }
        (SET_ALLOW_IN_CLUB_HQ, [club, allowed]) => {
            ClubEvent::SetHqAllowed(club.as_i64()?, on(allowed)?)
        }
        (REQUEST_CLUB_HQ_OPT_OUT_STATUS, [club]) => ClubEvent::HqStatus(club.as_i64()?),
        (SET_WORLD_TEXT_ID, [club, id]) => ClubEvent::SetWorldTextId(club.as_i64()?, text(id)?),
        (SET_ZONE_DAMAGEABLE, [club, zone, damageable]) => {
            ClubEvent::SetZoneDamageable(club.as_i64()?, bits(zone)?, on(damageable)?)
        }
        // A type or level the client has no name for is no change.
        (SET_ZONE_RESTRICT_TYPE, [club, zone, kind]) => {
            let by_account = match kind.as_i64()? {
                0 => true,
                1 => false,
                _ => return None,
            };
            ClubEvent::SetZoneRestrictType(club.as_i64()?, bits(zone)?, by_account)
        }
        (SET_ZONE_RESTRICT_PLAYER, [club, zone, account, level]) => {
            let modify = match level.as_i64()? {
                0 => true,
                1 => false,
                _ => return None,
            };
            let (club, zone) = (club.as_i64()?, bits(zone)?);
            ClubEvent::SetZoneRestrictPlayer(club, zone, account.as_i64()?, modify)
        }
        _ => return None,
    })
}

/// `StartPlacement (int type, int place, int slot)`: a fixture of the club's `clubfixtures` slot
/// set in the place of that `KFixtureType`'s group (FACT the layout and permission 18, research2
/// section 1.3); answered with `StartedPlacement (bool)`.
pub(crate) const START_PLACEMENT: &str = "StartPlacement";
/// `StartedPlacement (bool)`, the server's answer to [`START_PLACEMENT`] (FACT the client's
/// handler).
pub(crate) const STARTED_PLACEMENT: &str = "StartedPlacement";
/// `Remove (int type, int place, string)`: the fixture of that place taken up (FACT, permission
/// 18; the string UNKNOWN and not read); answered `Remove (int code)` (FACT the handler's layout).
pub(crate) const REMOVE_FIXTURE: &str = "Remove";
/// `LevelUp (int slot)`: the fixture of that slot raised a tier (FACT, permission 19); answered
/// `LevelUp (int code)`.
pub(crate) const LEVEL_UP: &str = "LevelUp";
/// `PayUpkeep (int type, int place)`: the rent of the fixture of that place paid (FACT,
/// permission 19); answered `PayUpkeep ()`.
pub(crate) const PAY_UPKEEP: &str = "PayUpkeep";
/// Field 4 of the fixture events: 419, the fixture service component 0x346 (FACT).
pub const FIXTURE_COMPONENT_ID: u32 = component(START_PLACEMENT);
/// The fixture events trvd serves (`fixture_event`); `WakeNpc` and `BanishNpc` are the Rally of
/// Heroes'.
pub const FIXTURE_EVENTS: [&str; 4] = [START_PLACEMENT, REMOVE_FIXTURE, LEVEL_UP, PAY_UPKEEP];

/// A fixture event, read ([`fixture_event`]): a place is its `KFixtureType` and its index in
/// that type's group, a slot the club's `clubfixtures` slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FixtureEvent {
    /// [`START_PLACEMENT`].
    Place {
        /// The place's type.
        kind: u8,
        /// The place.
        index: u8,
        /// The fixture's slot.
        slot: u32,
    },
    /// [`REMOVE_FIXTURE`].
    Remove {
        /// The place's type.
        kind: u8,
        /// The place.
        index: u8,
    },
    /// [`LEVEL_UP`].
    LevelUp {
        /// The fixture's slot.
        slot: u32,
    },
    /// [`PAY_UPKEEP`].
    Pay {
        /// The place's type.
        kind: u8,
        /// The place.
        index: u8,
    },
}

/// The fixture event `name` with `params`, in the forms of [`FIXTURE_EVENTS`]; `None` for any
/// other name or layout.
#[must_use]
pub(crate) fn fixture_event(name: &str, params: &[Param]) -> Option<FixtureEvent> {
    let small = |param: &Param| u8::try_from(param.as_i64()?).ok();
    let slot = |param: &Param| u32::try_from(param.as_i64()?).ok();
    Some(match (name, params) {
        (START_PLACEMENT, [kind, index, at]) => FixtureEvent::Place {
            kind: small(kind)?,
            index: small(index)?,
            slot: slot(at)?,
        },
        (REMOVE_FIXTURE, [kind, index, _]) => FixtureEvent::Remove {
            kind: small(kind)?,
            index: small(index)?,
        },
        (LEVEL_UP, [at]) => FixtureEvent::LevelUp { slot: slot(at)? },
        (PAY_UPKEEP, [kind, index]) => FixtureEvent::Pay {
            kind: small(kind)?,
            index: small(index)?,
        },
        _ => return None,
    })
}

/// An emote, `(int emote)`: the client sends it when its player emotes and shows the others' with
/// the animation the number names (FACT, the locomotion component's handler `FUN_140777150` and
/// its name table `FUN_1405c0c50`); the official server relayed it to the others (OBSERVED, rare,
/// s7-net-events section 14).
pub(crate) const START_EMOTE: &str = "StartEmote";
/// Field 4 of `StartEmote`: 44, the locomotion component 0x58, the set's component of it.
pub(crate) const EMOTE_COMPONENT_ID: u32 = component(START_EMOTE);

/// The client reseeds its shot generator, `(i64 seed)`, on the combat input 0x6A (FACT, its sender
/// `FUN_1402772e0` and the authority's handler `FUN_140767070`; no golden holds one,
/// docs/research/abilities-icemage.md section 3.7).
pub(crate) const RESYNC_RNG: &str = "ResyncRNG";

/// The crafting window's request to craft, `(string recipe, int count, i64 station)`, on the own
/// crafting component (FACT, the signature; OBSERVED 8 of 8: the recipe's file name and the
/// station's entity id).
pub(crate) const BEGIN_CRAFTING: &str = "BeginCrafting";
/// The crafting window's cancel, `()` (FACT). The name is generic, so it is the crafting
/// component's only with [`CRAFTING_COMPONENT_ID`].
pub(crate) const INTERRUPT: &str = "Interrupt";
/// The featured bench's purchase, `(string recipe)` (FACT, `FUN_1407576e0`).
pub(crate) const PURCHASE_FEATURED_CRAFTABLE: &str = "PurchaseFeaturedCraftable";
/// Field 4 of the crafting events: 61, the crafting component 0x7A, the set's component of
/// `BeginCrafting` (OBSERVED 8 of 8).
pub const CRAFTING_COMPONENT_ID: u32 = component(BEGIN_CRAFTING);
/// The crafting component's events (`crate::world::game`), each with [`CRAFTING_COMPONENT_ID`].
pub const CRAFTING_EVENTS: [&str; 3] = [BEGIN_CRAFTING, INTERRUPT, PURCHASE_FEATURED_CRAFTABLE];

/// The forge windows' request, `(int slot, int container, int type, i64 station, string booster,
/// int arg)` on the own 0x126 (FACT, its sender `FUN_140252c80`; OBSERVED in S1 with field 4 147);
/// the Ring Polisher's other form stays unhandled.
pub(crate) const UPGRADE_ITEM: &str = "UpgradeItem";
/// The gear window's request for a preview, `(int slot, int container, int type, string
/// booster)` on the own 0x126 (FACT, its sender `FUN_140252bb0` in the same vtable).
pub(crate) const PREVIEW_UPGRADE_ITEM: &str = "PreviewUpgradeItem";
/// The forge window's clear of its stored preview, `()` on the own 0x126 (FACT).
pub const CLEAR_STORED_ITEM: &str = "ClearStoredItem";
/// Field 4 of the forge events: 147, the own 0x126, the set's component of
/// [`CLEAR_STORED_ITEM`] (the set gives `UpgradeItem` the Ring Polisher's).
pub const FORGE_COMPONENT_ID: u32 = component(CLEAR_STORED_ITEM);
/// The forge events (`crate::world::game`), each with [`FORGE_COMPONENT_ID`].
pub const FORGE_EVENTS: [&str; 3] = [UPGRADE_ITEM, PREVIEW_UPGRADE_ITEM, CLEAR_STORED_ITEM];
/// The answer to a gem's upgrade, `(int result)`, an item RPC on the gem's 0x2D2 (FACT, its
/// handler; OBSERVED S1 as `(int 2)`).
pub(crate) const ON_UPGRADE_FINISHED: &str = "OnUpgradeFinished";
/// The gem component 0x2D2's index, 361, the set's component of [`ON_UPGRADE_FINISHED`].
pub(crate) const GEM_COMPONENT_ID: u32 = component(ON_UPGRADE_FINISHED);
/// A LOOT BOX window's open, `(int rule kind)` in `ReceiveItemRPCFromClient`'s wrapping on the
/// box's 0x1E2, field 4 the box's container (FACT, `FUN_14025cdb0`; OBSERVED 44 of 44), answered
/// with [`ON_UPGRADE_FINISHED`] on the same component.
pub(crate) const UPGRADE: &str = "Upgrade";
/// The lockbox component's index, 241, half its id ([`LOCKBOX_COMPONENT`]), the component of
/// [`UPGRADE`] (FACT; the set's `Upgrade` is another component's).
pub(crate) const LOCKBOX_COMPONENT_ID: u32 = (LOCKBOX_COMPONENT / 2) as u32;

/// The Loot Collector window's request, `(list<int> global slot, list<int> count, i64 station)`
/// on the own 0x214 (FACT, `FUN_140326870`; OBSERVED 22 of 22 with field 4 266).
pub(crate) const DECONSTRUCT: &str = "Deconstruct";
/// The answer when items were not collected, `(int collected, bool unknown, bool full)` on the
/// own 0x214 (FACT, its handler `FUN_140249380`).
pub(crate) const ON_DECONSTRUCT_FAILED: &str = "OnDeconstructFailed";
/// Field 4 of the Loot Collector's events: 266, the own 0x214.
pub const DECONSTRUCT_COMPONENT_ID: u32 = component(DECONSTRUCT);
/// What the window sends when a row is locked, `(int global slot)` on the own 0x214 (FACT,
/// `FUN_14066d7f0`; INFERRED a quest's hook), taken with no answer (ours).
pub(crate) const ON_ITEM_LOCKED: &str = "OnItemLocked";
/// The window's Buy Back, `(list<int> record key, list<int> count, i64 station)` on the own 0x214
/// (FACT, `FUN_14066d260`).
pub(crate) const BUY_BACK: &str = "BuyBack";
/// The answer when records were not bought back, `(int bought)` on the own 0x214 (FACT, its
/// handler `FUN_1402494b0`).
pub(crate) const ON_BUY_BACK_FAILED: &str = "OnBuyBackFailed";
/// The Claims window's look, `()` on the own 0x2E8, once per claim it lists (FACT,
/// `FUN_14063d760`; OBSERVED), answered by [`CLAIMS_SEEN_COMPLETED`] each.
pub const CLIENT_SEEN_ALL: &str = "ClientSeenAll";
/// The answer to [`CLIENT_SEEN_ALL`], `()` (FACT).
pub const CLAIMS_SEEN_COMPLETED: &str = "ClaimsSeenCompleted";
/// A claim's CLAIM, `(string id)` (FACT), answered by [`CLAIM_SUCCEEDED`] or [`CLAIM_FAILED`].
pub(crate) const CLIENT_CLAIMED: &str = "ClientClaimed";
/// The window's CLAIM ALL, `()` (FACT), answered by [`CLAIM_ALL_COMPLETED`].
pub(crate) const CLIENT_CLAIMED_ALL: &str = "ClientClaimedAll";
/// `(string id)` on the own 0x2E8 (FACT).
pub(crate) const CLAIM_SUCCEEDED: &str = "ClaimSucceeded";
/// `(string id, int code)` on the own 0x2E8 (FACT).
pub(crate) const CLAIM_FAILED: &str = "ClaimFailed";
/// `(list[string] claimed, list[string] failed, list[int] codes)` on the own 0x2E8 (FACT).
pub(crate) const CLAIM_ALL_COMPLETED: &str = "ClaimAllCompleted";
/// Field 4 of the claims' events: 372, the own 0x2E8.
pub const CLAIMS_COMPONENT_ID: u32 = component(CLIENT_SEEN_ALL);
/// A Star Bar fill, `()` on the own 0x148: the client's sound, particle and full bar; it grants
/// nothing (FACT).
pub(crate) const GRANT_STAR_BAR_REWARDS: &str = "GrantStarBarRewards";
/// Field 4 of [`GRANT_STAR_BAR_REWARDS`]: 164, the own 0x148.
pub(crate) const STAR_BAR_COMPONENT_ID: u32 = component(GRANT_STAR_BAR_REWARDS);
/// A full tome's fill, `(bool auto_use)` on the own 0x66: the client's particle, sound and "{0}
/// has activated!" (FACT, `FUN_14029f210`; OBSERVED once, `(uint 0)`).
pub(crate) const APPLY_LOOT_EFFECTS: &str = "ApplyLootEffects";
/// A chest's charge lost to a tome asleep, `()` on the own 0x66: "Your Tome is no longer gaining
/// charge" (FACT, `FUN_14029f6d0`; its trigger INFERRED).
pub(crate) const TOME_XP_NAG: &str = "TomeXPNag";
/// Field 4 of the tome events: 51, the own 0x66, which the set gives [`TOME_XP_NAG`] alone.
pub(crate) const TOMES_COMPONENT_ID: u32 = component(TOME_XP_NAG);
/// A world entry's login moment, `()` on the own 0xDA: the client's first of a run opens the
/// Welcome screen (FACT, `FUN_14026e790`).
pub(crate) const ON_LOGIN_BONUS: &str = "OnLoginBonus";
/// A badge tier the player earned, `(string group, int rank)`, on the own 0x252: its client plays
/// the badge's sound and particle and "Badge Acquired!" (FACT, `FUN_140604230`; OBSERVED form, 5
/// of 5 unlocks in the goldens).
pub(crate) const ON_COMPLETED_BADGE: &str = "OnCompletedBadge";
/// Field 4 of [`ON_COMPLETED_BADGE`]: 297, the own 0x252.
pub(crate) const BADGES_COMPONENT_ID: u32 = component(ON_COMPLETED_BADGE);
/// Field 4 of [`ON_LOGIN_BONUS`]: 109, the own 0xDA.
pub(crate) const LOGIN_BONUS_COMPONENT_ID: u32 = component(ON_LOGIN_BONUS);
/// The challenge alert shown, `()` on the own 0x250, sent at every fill of the challenge box: the
/// authority sets f6 to f3 when they differ (FACT, `FUN_140639670`; OBSERVED five, unanswered).
pub(crate) const SET_HAS_SEEN_CHALLENGE_ALERT: &str = "SetHasSeenChallengeAlert";
/// A challenge tier reached, `(string key, int level)` on the own 0x250: the client's sound, rumble
/// and particles (FACT, the authority's writer `FUN_1406392b0`, the client's reader `FUN_140212740`).
pub(crate) const ON_LEVEL_COMPLETED: &str = "OnLevelCompleted";
/// A tier's daily claim paid, `()` on the own 0x250 (FACT, `FUN_140639090`; the client does
/// nothing with it).
pub(crate) const ON_DAILY_BONUS_GRANTED: &str = "OnDailyBonusGranted";
/// Field 4 of the challenge events: 296, the own 0x250 (FACT, its registry index; 0x24C handles
/// the same names and has no fields).
pub(crate) const CHALLENGES_COMPONENT_ID: u32 = 296;

/// A club hero banished from its Hero Rally Point, `(int point, string)` on the own 0x346, the
/// club fixture placement (FACT the signature and the component, exe-103-457's net events;
/// INFERRED the point, as the admin's `/banishnpcslot [npcSlot]`; the string UNKNOWN);
/// `crate::world::host`'s `club_heroes`. The set has no `WakeNpc`, and heroes never sleep.
pub(crate) const BANISH_NPC: &str = "BanishNpc";
/// Field 4 of [`BANISH_NPC`]: 419, the own 0x346.
pub(crate) const FIXTURE_PLACEMENT_COMPONENT_ID: u32 = component(BANISH_NPC);

/// The point a [`BANISH_NPC`] names; `None` in another layout.
#[must_use]
pub(crate) fn banished_point(params: &[Param]) -> Option<u8> {
    match params {
        [point, _] => u8::try_from(point.as_i64()?).ok(),
        _ => None,
    }
}

/// A Delve Gateway's selector stepped, `(int64 gateway, int depth)` (OBSERVED, gap-1-9 §3;
/// `crate::world::host::delves::gateway`).
pub(crate) const UPDATE_DEPTH: &str = "UpdateDepth";
/// A Delve Gateway's Ready, `(int64 gateway, int depth)` (OBSERVED).
pub(crate) const ON_READY: &str = "OnReady";
/// A Delve Gateway's Rush, `(int64 gateway)` (OBSERVED).
pub(crate) const ON_RUSH: &str = "OnRush";
/// Field 4 of the gateway's requests: 1003, the own 0x7D6's registry index (OBSERVED: the exe's
/// table names no component for them).
pub(crate) const MATCHMAKING_COMPONENT_ID: u32 = 1003;
/// The gateway's requests trvd serves (`crate::world::game`), each with
/// [`MATCHMAKING_COMPONENT_ID`].
pub(crate) const GATEWAY_EVENTS: [&str; 3] = [UPDATE_DEPTH, ON_READY, ON_RUSH];

/// A gateway request's gateway and depth: `(int64, int)` or `(int64)`. `None` in another layout.
#[must_use]
pub(crate) fn gateway_request(params: &[Param]) -> Option<(u64, Option<i64>)> {
    let gateway = match params.first()? {
        Param::Int64(id) | Param::Int(id) => u64::try_from(*id).ok()?,
        Param::Uint(id) => *id,
        _ => return None,
    };
    let depth = match params.get(1) {
        None => None,
        Some(Param::Int(depth) | Param::Int64(depth)) => Some(*depth),
        Some(Param::Uint(depth)) => i64::try_from(*depth).ok(),
        Some(_) => return None,
    };
    (params.len() <= 2).then_some((gateway, depth))
}

/// An adventure taken from its giver, `(string id, int64 giver)` on the own 0x23A (FACT, the
/// client's sender `FUN_1403c1640`; OBSERVED in c1); `crate::world::host`'s `adventures`.
pub(crate) const REQUEST_ADVENTURE: &str = "RequestAdventure";
/// The tracked objective, `(string id)` (FACT, `FUN_140726ba0`; OBSERVED sent by itself after an
/// accept).
pub(crate) const TRACK_OBJECTIVE: &str = "TrackObjective";
/// An objective given up ("Remove Adventure"), `(string id, string)` (FACT, `FUN_1407252f0`: two
/// strings; the second UNKNOWN).
pub(crate) const REMOVE_OBJECTIVE: &str = "RemoveObjective";
/// A state's hidden flag, `(string id, bool)` (FACT, the sender `FUN_1407268a0`, reached through a
/// vtable alone: its UI UNKNOWN); the authority sets the state's base f1.
pub(crate) const SET_HIDDEN: &str = "SetHidden";
/// An objective done, `(string id)` on the own 0x23A (FACT, the client's reader `FUN_140724f90`;
/// OBSERVED first in its frame).
pub(crate) const ON_COMPLETED_OBJECTIVE: &str = "OnCompletedObjective";
/// A window opened, `(string name)` on the own 0x23A (FACT, the set's signature; OBSERVED: sent
/// for `ClaimsUI`, `StoreUI`, `ActivityTrackerUI` and `WelcomeUI` while a step of that window was
/// held, and at no other window's opening): the `activeUI` objectives' hook.
pub(crate) const SEND_EVENT_ACTIVE_UI: &str = "SendEventActiveUI";
/// Field 4 of the objectives' events: 285, the own 0x23A.
pub(crate) const OBJECTIVES_COMPONENT_ID: u32 = component(REQUEST_ADVENTURE);
const _: () = assert!(component(SEND_EVENT_ACTIVE_UI) == OBJECTIVES_COMPONENT_ID);
/// The objectives' requests trvd serves (`crate::world::game`), each with
/// [`OBJECTIVES_COMPONENT_ID`].
pub(crate) const OBJECTIVE_EVENTS: [&str; 5] = [
    REQUEST_ADVENTURE,
    TRACK_OBJECTIVE,
    REMOVE_OBJECTIVE,
    SET_HIDDEN,
    SEND_EVENT_ACTIVE_UI,
];

/// The id and giver of a [`REQUEST_ADVENTURE`]; `None` in another layout.
#[must_use]
pub(crate) fn adventure_request(params: &[Param]) -> Option<(String, i64)> {
    match params {
        [id, giver] => Some((
            String::from_utf8(id.as_text()?.to_vec()).ok()?,
            giver.as_i64()?,
        )),
        _ => None,
    }
}

/// The id and flag of a [`SET_HIDDEN`]; `None` in another layout.
#[must_use]
pub(crate) fn hidden_request(params: &[Param]) -> Option<(String, bool)> {
    match params {
        [id, Param::Uint(flag @ (0 | 1))] => {
            Some((String::from_utf8(id.as_text()?.to_vec()).ok()?, *flag == 1))
        }
        _ => None,
    }
}

/// The id a [`TRACK_OBJECTIVE`] or [`REMOVE_OBJECTIVE`] names first, or the window a
/// [`SEND_EVENT_ACTIVE_UI`] names; `None` in another layout.
#[must_use]
pub(crate) fn objective_named(params: &[Param]) -> Option<String> {
    String::from_utf8(params.first()?.as_text()?.to_vec()).ok()
}
/// What a claim modifier (0x39A, index 461) gave so far, `(float)`, an effect RPC of its effect
/// to the holder, `ReceiveEffectRPC` with field 4 129: the client sets its s1 f2 (FACT, the
/// authority's sender `FUN_1405d4b80`, the client's reader `FUN_1405d4ac0`).
pub(crate) const SET_QUANTITY_GAINED: &str = "SetQuantityGained";
/// The New Player Rewards window shown, `()` on the own 0x350: its days unlocked claimed (FACT,
/// `FUN_1406995d0`).
pub const NOTIFY_OPENED_UI: &str = "NotifyOpenedUI";
/// The window's ask for a new day, `()` on the own 0x350 (FACT, `FUN_1406997e0`).
pub const REFRESH_DAILY_REWARDS: &str = "RefreshDailyRewards";
/// Field 4 of the New Player Rewards' events: 424, the own 0x350.
pub const LOGIN_REWARDS_COMPONENT_ID: u32 = component(NOTIFY_OPENED_UI);
/// A leaderboard's page, `(i64 board, int first, int last, i64 request)` on the own 0x2D4 (FACT,
/// `FUN_14025a090`), answered with `WORLD_LEADERBOARD_ENTRIES`.
pub(crate) const GET_LEADERBOARD: &str = "GetLeaderboardInternal";
/// The rows around the player, `(i64 board, int radius, i64 request)` (FACT, `FUN_14025a3d0`),
/// which a board's opening asks first.
pub(crate) const GET_LEADERBOARD_RADIUS: &str = "GetLeaderboardRadiusInternal";
/// The rows of the player's friends, `(i64 board, list[i64] ids, i64 request)` (FACT,
/// `FUN_14025a200`).
pub(crate) const GET_LEADERBOARD_FRIENDS: &str = "GetLeaderboardFriendsInternal";
/// The same with the friends' count first, `(i64 board, int count, list[i64] ids, i64 request)`
/// (FACT, `FUN_14025a590`).
pub(crate) const GET_LEADERBOARD_RADIUS_FRIENDS: &str = "GetLeaderboardRadiusFriendsInternal";
/// A board ticked Favorite, `(i64 board)` (FACT, the authority's `FUN_1406900e0`).
pub const ADD_FAVORITE: &str = "AddFavorite";
/// A board's Favorite unticked, `(i64 board)` (FACT).
pub const REMOVE_FAVORITE: &str = "RemoveFavorite";
/// Field 4 of the leaderboard requests and the favourites: 362, the own 0x2D4.
pub const LEADERBOARDS_COMPONENT_ID: u32 = component(GET_LEADERBOARD);
/// The leaderboard requests (`crate::world::game`), each with [`LEADERBOARDS_COMPONENT_ID`].
pub const BOARD_REQUESTS: [&str; 4] = [
    GET_LEADERBOARD,
    GET_LEADERBOARD_RADIUS,
    GET_LEADERBOARD_FRIENDS,
    GET_LEADERBOARD_RADIUS_FRIENDS,
];

/// A trade's start with a player listed at the same trading post, `(i64 post, i64 other)` on the
/// own Escrow 0xE2 (FACT, its reader `FUN_14026aa90`, the authority's `FUN_1406d01b0`; the
/// protocol map's one int64 is wrong).
pub(crate) const INITIATE_TRADE: &str = "InitiateTrade";
/// LOCK IN, `()` on the own 0xE2 (FACT, `FUN_1407b3ba0`).
pub(crate) const LOCK_INVENTORY: &str = "LockInventory";
/// ACCEPT, `()` on the own 0xE2 (FACT, `FUN_1407b2a60`).
pub(crate) const ACCEPT_OFFER: &str = "AcceptOffer";
/// The trade window closed or opened again, `()` on the own 0xE2 (FACT, `FUN_1407b2f30`).
pub(crate) const CANCEL_TRADE: &str = "CancelTrade";
/// Field 4 of the trade's requests: 113, the own Escrow 0xE2.
pub(crate) const ESCROW_COMPONENT_ID: u32 = component(INITIATE_TRADE);
/// `InvitePlayer (string name, int)` on the inviter's own 0x2F0: `/joinme`, the chat menu's and
/// the Friends window's Invite (FACT `FUN_140686650`, `FUN_14024dca0`; the int UNKNOWN).
pub(crate) const INVITE_PLAYER: &str = "InvitePlayer";
/// `JoinPlayer (string name)` on the joiner's own 0x2F0: the Friends window's JOIN and an
/// invite's JOIN (FACT `FUN_14033a060`, `FUN_140257a10`).
pub(crate) const JOIN_PLAYER: &str = "JoinPlayer";
/// `NotifyIniviteSent (string, bool)`, the server's acknowledgement of an invite (FACT
/// `FUN_140258f80`; the exe's spelling).
pub(crate) const NOTIFY_INVITE_SENT: &str = "NotifyIniviteSent";
/// `OnRequestDenied (int reason, bool invite)`, an invite or a join refused (FACT `FUN_140259310`;
/// the 103-457 net-event seed lacks it, the 475 exe holds the name).
pub(crate) const ON_REQUEST_DENIED: &str = "OnRequestDenied";
/// The world invites' component 0x2F0, index 376: field 4 of [`INVITE_PLAYER`], [`JOIN_PLAYER`]
/// and the server's answers on it (FACT).
pub(crate) const SOCIAL_COMPONENT_ID: u32 = component(INVITE_PLAYER);
/// `RequestSpecificWorld (int64 world)` on the own 0x2F0 (FACT, its handler on the authority
/// `FUN_1406b6830`): a move to that world, the world on the wire.
pub(crate) const REQUEST_SPECIFIC_WORLD: &str = "RequestSpecificWorld";
/// `AddToFavorites ()` on the own 0x114: the Homeworld Heart's like of the world the player stands
/// in (FACT, the heart's interaction `FUN_14071f5e0` sends it when the world is no favourite).
pub(crate) const ADD_TO_FAVORITES: &str = "AddToFavorites";
/// `RemoveFromFavorites (int64 world)` on the own 0x114: the heart's unlike of its world, and the
/// Liked Worlds window's delete (FACT, `FUN_14071f5e0`, `FUN_1403681e0`).
pub(crate) const REMOVE_FROM_FAVORITES: &str = "RemoveFromFavorites";
/// Field 4 of the favourites' events: 138, the own 0x114.
pub(crate) const WORLD_LOG_COMPONENT_ID: u32 = component(ADD_TO_FAVORITES);
/// `LikeStatusChanged (int64 player, bool liked)` on a Homeworld Heart (OBSERVED 2, cl).
pub(crate) const LIKE_STATUS_CHANGED: &str = "LikeStatusChanged";
/// Field 4 of [`LIKE_STATUS_CHANGED`]: 139, the heart's 0x116 (OBSERVED 2; exe-103-457 gives the
/// event no component).
pub(crate) const HEART_COMPONENT_ID: u32 = 139;
/// The trade's requests (`crate::world::game`), each with [`ESCROW_COMPONENT_ID`].
pub(crate) const TRADE_EVENTS: [&str; 4] =
    [INITIATE_TRADE, LOCK_INVENTORY, ACCEPT_OFFER, CANCEL_TRADE];
/// A tether invite, `(i64 target)` on the inviter's own 0x33A (FACT, the schema; the authority's
/// rules `FUN_1407a60e0`). "Invite" is also a club event: told apart by field 4.
pub(crate) const TETHER_INVITE: &str = "Invite";
/// A tether leave, `(i64 player)` on the own 0x33A (FACT the form and `FUN_1407a8710`); ours
/// that another player than the sender is its leader's kick.
pub(crate) const TETHER_LEAVE: &str = "Leave";
/// A tether kick, a third request of the 0x33A dispatcher `FUN_1407a6d70` (FACT the name,
/// `0x140ffe048`; its handler a stub, so the form `(i64 player)` and the leader's alone ours).
pub(crate) const TETHER_KICK: &str = "Kick";
/// `()` on the own 0x33A: the pending tether invite taken (FACT `FUN_1407a64d0`).
pub(crate) const ON_ACCEPT_INVITATION: &str = "OnAcceptInvitation";
/// `()` on the own 0x33A: the pending tether invite refused (FACT `FUN_1407a6670`).
pub(crate) const ON_DECLINE_INVITATION: &str = "OnDeclineInvitation";
/// `(int group, i64 inviter)` on the invitee's 0x33A, -1 for a group the accept makes (FACT, the
/// schema and `FUN_1407a60e0`).
pub(crate) const ON_INVITED: &str = "OnInvited";
/// `(int code)` on a player's 0x33A: 1 MaxCapacity, 2 InvalidGroup, 3 InvalidTarget,
/// 4 InvitationDeclined, 5 InvitationCooldown (FACT `FUN_1401630e0`).
pub(crate) const ON_TETHER_ERROR: &str = "OnError";
/// Field 4 of the tether's events: 413, the own 0x33A.
pub(crate) const TETHER_COMPONENT_ID: u32 = component(ON_ACCEPT_INVITATION);
/// The tether's requests (`crate::world::game`), each with [`TETHER_COMPONENT_ID`].
pub(crate) const TETHER_EVENTS: [&str; 5] = [
    TETHER_INVITE,
    TETHER_LEAVE,
    TETHER_KICK,
    ON_ACCEPT_INVITATION,
    ON_DECLINE_INVITATION,
];
/// `InvitePlayerToPVPTeam (string name)` on the inviter's own 0x2F0 (FACT `FUN_140686200`, the
/// Friends window's OnInviteToJoinPVP).
pub(crate) const INVITE_PLAYER_TO_PVP_TEAM: &str = "InvitePlayerToPVPTeam";
/// `RespondToPVPInvite (i64 invite, int code)` on the invitee's own 0x2F0 (FACT `FUN_140686910`).
pub(crate) const RESPOND_TO_PVP_INVITE: &str = "RespondToPVPInvite";
/// `OnJoinPVPResponse (i64 invite, i64, string, bool)` on the invitee's own 0x2F0, after an
/// accepted invite's `PVP_INVITE` code 0 (FACT `FUN_140255610`).
pub(crate) const ON_JOIN_PVP_RESPONSE: &str = "OnJoinPVPResponse";
/// A player listed at a trading post, `(i64 player)` on the post's 0x3C, to every player near it
/// (FACT, `FUN_1407b40f0`; OBSERVED 5 of 5 with field 4 30); the schema gives it both ways, so a
/// client-sent one naming its own player is taken as a use of the post (ours).
pub(crate) const PENDING_PLAYER_ADDED: &str = "PendingPlayerAdded";
/// A player off a post's list, `(i64 player)` on the post's 0x3C (FACT; OBSERVED 5 of 5).
pub(crate) const PENDING_PLAYER_REMOVED: &str = "PendingPlayerRemoved";
/// A trade's end, `(int key, int reason)` on the post's 0x3C (FACT, its reader `FUN_140780470`;
/// the protocol map's one int is wrong): reason 0 done, 1 cancelled, any other failed.
pub(crate) const TRADE_TERMINATED: &str = "TradeTerminated";
/// Field 4 of the trading post's events: 30, the post's 0x3C.
pub(crate) const TRADE_POST_COMPONENT_ID: u32 = component(PENDING_PLAYER_ADDED);
/// The trade limits' notice, `(int kind, int _, int code)` on the own player's 0x7FE (FACT, its
/// reader `FUN_1401347a0` and handler `FUN_140134e10` by the vtable's 0xd0 slot): kind 1 shows
/// `$PleaseContactCSForSupport` with `code` for `{0}`, as a notice and a chat line. The protocol
/// map's empty parameter list is wrong.
pub(crate) const TRADE_LIMIT_CHANGED: &str = "TradeLimitChanged";
/// Field 4 of [`TRADE_LIMIT_CHANGED`]: 1023, the own 0x7FE.
pub(crate) const TRADE_LIMITS_COMPONENT_ID: u32 = component(TRADE_LIMIT_CHANGED);

/// The Marketplace's requests on the own 0x290, each with a fresh `i64` request id first that its
/// answer echoes (FACT, their senders; trading design F23). `AddListingInternal (req, listing
/// slot, container index, item slot, quantity, string currency, price)`.
pub(crate) const ADD_LISTING: &str = "AddListingInternal";
/// `(req, string listing id, string currency, int price, string item, int quantity)`.
pub(crate) const PURCHASE_LISTING: &str = "PurchaseListingInternal";
/// `(req, int listing slot)`.
pub(crate) const CANCEL_LISTING: &str = "CancelListingInternal";
/// `(req, int listing slot)`: a sold listing's pay.
pub(crate) const CLAIM_LISTING: &str = "ClaimListingInternal";
/// `(req, int listing slot)`: an expired listing's item back.
pub(crate) const CLAIM_EXPIRED_LISTING: &str = "ClaimExpiredListingInternal";
/// `(req, string binfab filter)`, answered by `WORLD_MARKET_LISTINGS` (`crate::protocol`'s
/// `market_listings`).
pub(crate) const GET_LISTINGS: &str = "GetListingsInternal";
/// `(req, string item, string currency)`: the sell tab's price comparison (FACT, `FUN_140205be0`;
/// the protocol map's `(int64, string)` is wrong).
pub(crate) const GET_LISTING_DETAILS: &str = "GetSpecificListingDetailsInternal";
/// `(string binfab filter)`, which the client also keeps in its own 0x290 f1.
pub(crate) const SET_SEARCH_FILTERS: &str = "SetDefaultSearchFilters";
/// `(string binfab filter)`, which the client also keeps in its own 0x290 f3.
pub(crate) const SET_SELL_FILTERS: &str = "SetDefaultSellFilters";
/// A seller's listing bought, `(string listing id)`, to the seller (FACT, `FUN_140206340`).
pub(crate) const LISTING_PURCHASED: &str = "OnListingPurchased";
/// Field 4 of the Marketplace's requests and answers: 328, the own 0x290.
pub const MARKET_COMPONENT_ID: u32 = component(LISTING_PURCHASED);

/// The Marketplace's requests trvd reads (`crate::world::game`, `market_ask`), each with
/// [`MARKET_COMPONENT_ID`].
pub const MARKET_EVENTS: [&str; 9] = [
    ADD_LISTING,
    PURCHASE_LISTING,
    CANCEL_LISTING,
    CLAIM_LISTING,
    CLAIM_EXPIRED_LISTING,
    GET_LISTINGS,
    GET_LISTING_DETAILS,
    SET_SEARCH_FILTERS,
    SET_SELL_FILTERS,
];

/// A Marketplace request, read ([`market_ask`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MarketAsk {
    /// `AddListingInternal`.
    AddListing(AddListing),
    /// `PurchaseListingInternal`.
    Purchase(PurchaseListing),
    /// `CancelListingInternal`, `ClaimListingInternal` or `ClaimExpiredListingInternal (req,
    /// listing slot)`.
    Slot {
        /// Which of the three.
        kind: SlotAsk,
        /// The client's id of the request.
        request: i64,
        /// The listing slot.
        slot: i64,
    },
    /// `GetListingsInternal (req, filter)`: the filter's binfab, as it came.
    GetListings {
        /// The client's id of the request.
        request: i64,
        /// The filter object's bytes.
        filter: Vec<u8>,
    },
    /// `GetSpecificListingDetailsInternal (req, item, currency)`.
    Details {
        /// The client's id of the request.
        request: i64,
        /// The item's path.
        item: String,
        /// The currency's path.
        currency: String,
    },
    /// `SetDefaultSearchFilters (filter)`: the filter's binfab.
    SearchFilters(Vec<u8>),
    /// `SetDefaultSellFilters (filter)`: the filter's binfab.
    SellFilters(Vec<u8>),
}

/// `AddListingInternal (req, listing slot, container index, item slot, quantity, currency,
/// price)` (FACT, `FUN_140204820`), its numbers as they came.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AddListing {
    /// The client's id of the request.
    pub request: i64,
    /// The listing slot.
    pub slot: i64,
    /// The item's container index (a container's own index with its local slot, or 8 with a
    /// global slot).
    pub container: i64,
    /// The item's slot.
    pub item_slot: i64,
    /// How many.
    pub count: i64,
    /// The currency's item path.
    pub currency: String,
    /// The total price.
    pub price: i64,
}

/// `PurchaseListingInternal (req, listing id, currency, price, item, quantity)` (FACT, its sender;
/// design F23): the listing as the buyer's search record showed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PurchaseListing {
    /// The client's id of the request.
    pub request: i64,
    /// The listing's id.
    pub id: String,
    /// The currency's item path.
    pub currency: String,
    /// The total price.
    pub price: i64,
    /// The item's path.
    pub item: String,
    /// How many.
    pub count: i64,
}

/// A Marketplace request that names one of the seller's own listing slots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SlotAsk {
    /// `CancelListingInternal`: an open listing taken down, its stack back.
    Cancel,
    /// `ClaimListingInternal`: a sold listing's pay.
    Claim,
    /// `ClaimExpiredListingInternal`: an expired or revoked listing's stack back.
    ClaimExpired,
}

/// The Marketplace request `name` with `params`, in the layouts of [`MARKET_EVENTS`]; `None` for
/// any other.
#[must_use]
pub(crate) fn market_ask(name: &str, params: &[Param]) -> Option<MarketAsk> {
    let bytes = |param: &Param| match param {
        Param::Text(text) => Some(text.expose().clone()),
        _ => None,
    };
    let text = |param: &Param| String::from_utf8(bytes(param)?).ok();
    Some(match (name, params) {
        (ADD_LISTING, [request, slot, container, item_slot, count, currency, price]) => {
            MarketAsk::AddListing(AddListing {
                request: request.as_i64()?,
                slot: slot.as_i64()?,
                container: container.as_i64()?,
                item_slot: item_slot.as_i64()?,
                count: count.as_i64()?,
                currency: text(currency)?,
                price: price.as_i64()?,
            })
        }
        (PURCHASE_LISTING, [request, id, currency, price, item, count]) => {
            MarketAsk::Purchase(PurchaseListing {
                request: request.as_i64()?,
                id: text(id)?,
                currency: text(currency)?,
                price: price.as_i64()?,
                item: text(item)?,
                count: count.as_i64()?,
            })
        }
        (CANCEL_LISTING | CLAIM_LISTING | CLAIM_EXPIRED_LISTING, [request, slot]) => {
            let kind = match name {
                CANCEL_LISTING => SlotAsk::Cancel,
                CLAIM_LISTING => SlotAsk::Claim,
                _ => SlotAsk::ClaimExpired,
            };
            MarketAsk::Slot {
                kind,
                request: request.as_i64()?,
                slot: slot.as_i64()?,
            }
        }
        (GET_LISTINGS, [request, filter]) => MarketAsk::GetListings {
            request: request.as_i64()?,
            filter: bytes(filter)?,
        },
        (GET_LISTING_DETAILS, [request, item, currency]) => MarketAsk::Details {
            request: request.as_i64()?,
            item: text(item)?,
            currency: text(currency)?,
        },
        (SET_SEARCH_FILTERS, [filter]) => MarketAsk::SearchFilters(bytes(filter)?),
        (SET_SELL_FILTERS, [filter]) => MarketAsk::SellFilters(bytes(filter)?),
        _ => return None,
    })
}

/// What a leaderboard request asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BoardAsk {
    /// The positions `first` to `last`, from 1.
    Page(i32, i32),
    /// The positions within the radius of the player's.
    Radius(i32),
    /// The rows of these accounts and the player's, ranked among themselves.
    Friends(Vec<i64>),
}

/// A leaderboard request: its board, what it asks and its id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BoardRequest {
    /// The board; the Shadow Tower's are negative.
    pub board: i64,
    /// What it asks for.
    pub ask: BoardAsk,
    /// The client's id of the request, which the answer names.
    pub request: i64,
}

/// The leaderboard request `name` with `params`, in the forms of [`BOARD_REQUESTS`]; `None` for
/// any other.
#[must_use]
pub(crate) fn board_request(name: &str, params: &[Param]) -> Option<BoardRequest> {
    let int = |param: &Param| i32::try_from(param.as_i64()?).ok();
    let (board, ask, request) = match (name, params) {
        (GET_LEADERBOARD, [board, first, last, request]) => {
            (board, BoardAsk::Page(int(first)?, int(last)?), request)
        }
        (GET_LEADERBOARD_RADIUS, [board, radius, request]) => {
            (board, BoardAsk::Radius(int(radius)?), request)
        }
        (GET_LEADERBOARD_FRIENDS, [board, Param::List(ids), request])
        | (GET_LEADERBOARD_RADIUS_FRIENDS, [board, _, Param::List(ids), request]) => {
            let ids = ids.iter().filter_map(Param::as_i64).collect();
            (board, BoardAsk::Friends(ids), request)
        }
        _ => return None,
    };
    Some(BoardRequest {
        board: board.as_i64()?,
        ask,
        request: request.as_i64()?,
    })
}

/// The progression window's first look at a system, `(string system)` on the own 0x7E8 (FACT,
/// its sender `FUN_1405e5570`; `crate::world::host`'s `progression` module).
pub(crate) const TOUCH_PROGRESSION_SYSTEM: &str = "TouchProgressionSystem";
/// A node's unlock for its cost, `(string system, string node)` (FACT, `FUN_1405e57b0`).
pub(crate) const UNLOCK_NODE: &str = "UnlockNode";
/// A node's upgrade, `(string system, string node)`: the same name as the lockbox's [`UPGRADE`],
/// told apart by field 4 (FACT, `FUN_1405e5d00`).
pub(crate) const PROGRESSION_UPGRADE: &str = UPGRADE;
/// A node's downgrade, `(string system, string node, bool force)` (FACT, `FUN_1405e3d90`).
pub(crate) const DOWNGRADE: &str = "Downgrade";
/// The window's refund, `(string system, bool free)` (FACT, `FUN_1405e4c40`).
pub(crate) const REFUND_SYSTEM: &str = "RefundSystem";
/// The window's reset, `(string system)` (FACT, `FUN_1405e5350`).
pub(crate) const RESET_SYSTEM: &str = "ResetSystem";
/// The authority's one answer, `()`: the window redraws (FACT, `FUN_1405e29b0`).
pub(crate) const CLIENT_REFRESH_PROGRESSION_UI: &str = "ClientRefreshProgressionUI";
/// Field 4 of the progression events: 1012, the own 0x7E8.
pub(crate) const PROGRESSION_COMPONENT_ID: u32 = component(TOUCH_PROGRESSION_SYSTEM);
/// The progression window's requests (`crate::world::game`), each with
/// [`PROGRESSION_COMPONENT_ID`].
pub(crate) const PROGRESSION_EVENTS: [&str; 6] = [
    TOUCH_PROGRESSION_SYSTEM,
    UNLOCK_NODE,
    PROGRESSION_UPGRADE,
    DOWNGRADE,
    REFUND_SYSTEM,
    RESET_SYSTEM,
];

/// What a progression request asks of its system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ProgressionAsk {
    /// [`TOUCH_PROGRESSION_SYSTEM`].
    Touch,
    /// [`UNLOCK_NODE`] of the node.
    Unlock(String),
    /// [`PROGRESSION_UPGRADE`] of the node.
    Upgrade(String),
    /// [`DOWNGRADE`] of the node; its force flag is not the client's to set (ours).
    Downgrade(String),
    /// [`REFUND_SYSTEM`]; its free flag is not the client's to set (ours).
    Refund,
    /// [`RESET_SYSTEM`].
    Reset,
}

/// The progression request `name` with `params`, its system and what it asks, in the forms of
/// [`PROGRESSION_EVENTS`] (the flags after the strings not read); `None` for any other.
#[must_use]
pub(crate) fn progression_request(
    name: &str,
    params: &[Param],
) -> Option<(String, ProgressionAsk)> {
    let text = |param: &Param| match param {
        Param::Text(text) => std::str::from_utf8(text.expose()).ok().map(str::to_owned),
        _ => None,
    };
    let (system, ask) = match (name, params) {
        (TOUCH_PROGRESSION_SYSTEM, [system]) => (system, ProgressionAsk::Touch),
        (UNLOCK_NODE, [system, node]) => (system, ProgressionAsk::Unlock(text(node)?)),
        (PROGRESSION_UPGRADE, [system, node]) => (system, ProgressionAsk::Upgrade(text(node)?)),
        (DOWNGRADE, [system, node, ..]) => (system, ProgressionAsk::Downgrade(text(node)?)),
        (REFUND_SYSTEM, [system, ..]) => (system, ProgressionAsk::Refund),
        (RESET_SYSTEM, [system]) => (system, ProgressionAsk::Reset),
        _ => return None,
    };
    Some((text(system)?, ask))
}

/// An NPC store's buy, `(uint catalog, uint offer)` on the player's own 0x21C (FACT, its sender
/// `FUN_14017a6c0` and the authority's `FUN_140700140`; the set's single uint is the extractor's
/// miss; `crate::world::host`'s `merchants` module).
pub(crate) const PURCHASE: &str = "Purchase";
/// The store window closed or its player walked away, `()` on the same component (FACT,
/// `FUN_1406ffd60`); nothing answers it.
pub(crate) const NOTIFY_FINISHED: &str = "NotifyFinished";
/// The authority's answer to every [`PURCHASE`], `(uint offer, bool ok)` (FACT, `FUN_140700140`);
/// the set gives it no component, so it goes on [`MERCHANT_COMPONENT_ID`] as its request came.
pub(crate) const ON_PURCHASE_COMPLETED: &str = "OnPurchaseCompleted";
/// Field 4 of the NPC store's events: 270, the player's own 0x21C.
pub(crate) const MERCHANT_COMPONENT_ID: u32 = component(PURCHASE);
/// An NPC store's reset, `()` on the store's own 0x218: the authority sends it at each daily
/// reset as it renews its offers' keys (FACT, `FUN_1406fe100`; OBSERVED after every store's
/// spawn in tf).
pub(crate) const ON_DAILY_RESET: &str = "OnDailyReset";
/// An event an offer of an NPC store names started, `(string name)` on its 0x218 (FACT,
/// `FUN_1406fded0`).
pub(crate) const ON_EVENT_STARTED: &str = "OnEventStarted";
/// An event an offer of an NPC store names ended, `(string name)` on its 0x218 (FACT, the
/// client's handler of 0x218).
pub(crate) const ON_EVENT_ENDED: &str = "OnEventEnded";
/// Field 4 of an NPC store's own events: 268, its 0x218.
pub(crate) const NPC_STORE_COMPONENT_ID: u32 = component(ON_DAILY_RESET);
/// Field 4 of the barbershop's events: 110, the own head 0xDC (`crate::world::host`'s
/// `barbershop`).
pub(crate) const HEAD_COMPONENT_ID: u32 = component("ApplyPreview");
/// The barbershop window's events on the own 0xDC, each with [`HEAD_COMPONENT_ID`] (OBSERVED, na
/// 08:52; `DiscardPreview` FACT, the exe's events of 0xDC).
pub(crate) const HEAD_EVENTS: [&str; 9] = [
    "SetPreviewMode",
    "SetRace",
    "SetHeadModel",
    "SetHairModel",
    "SetEyeModel",
    "SetHairColor",
    "SetEyeColor",
    "ApplyPreview",
    "DiscardPreview",
];

/// The NPC store's requests (`crate::world::game`), each with [`MERCHANT_COMPONENT_ID`].
pub(crate) const MERCHANT_EVENTS: [&str; 2] = [PURCHASE, NOTIFY_FINISHED];

/// The catalog and offer of a [`PURCHASE`], integers of any kind; `None` in another layout.
#[must_use]
pub(crate) fn purchase_offer(params: &[Param]) -> Option<(u64, u64)> {
    match params {
        [catalog, offer] => Some((
            u64::try_from(catalog.as_i64()?).ok()?,
            u64::try_from(offer.as_i64()?).ok()?,
        )),
        _ => None,
    }
}

/// The Loot Collector's events (`crate::world::game`), each with [`DECONSTRUCT_COMPONENT_ID`].
pub const DECONSTRUCT_EVENTS: [&str; 3] = [DECONSTRUCT, BUY_BACK, ON_ITEM_LOCKED];
/// An item's Loot Collector lock its player set, `(bool)` in `ReceiveItemRPCFromClient`'s
/// wrapping on the item's 0x62 (FACT, `FUN_140769280`; OBSERVED 1 of 1 as `(uint 0)`).
pub(crate) const SET_DECONSTRUCT_LOCKED: &str = "SetDeconstructLocked";
/// The identity component 0x62's index, 49, the component of [`SET_DECONSTRUCT_LOCKED`].
pub(crate) const IDENTITY_COMPONENT_ID: u32 = component(SET_DECONSTRUCT_LOCKED);

/// An item used up, `(i64, i64)` on its collectable component (a recipe item, an unlocker) or its
/// dragon soul component: one sender serves both client classes (FACT, `FUN_140249cd0` in both
/// vtables; the values are UNKNOWN). It comes as the RPC of that name in
/// `ReceiveItemRPCFromClient`'s wrapping, field 4 the bag, right after the item's
/// `BeginOrQueueInteraction` with the same counter (OBSERVED 4 of 4, the hub golden's dragon
/// souls, on [`DRAGON_SOUL_COMPONENT_ID`]).
pub const CONSUME: &str = "Consume";
/// The answer to [`CONSUME`]. On the collectable component `(i64, uint)`: the client plays its
/// effect and sound and, for a second value of 0, shows its collection prompt (FACT,
/// `FUN_140237640`). On the dragon soul component `(i64 entity)`: the client plays the soul's sound
/// and particle (0x25A fields 2 and 3) on that entity when it is not 0, then shows "Ascended {0}
/// {1} Dragon Souls" (FACT, `FUN_14024a150`, `FUN_140249e00`; OBSERVED 4 of 4 the own entity).
pub(crate) const ON_CONSUMED: &str = "OnConsumed";
/// A title item's use done or refused on its 0x812, each with the own entity first (FACT
/// `FUN_1405e81a0`, `FUN_1401646d0`; `crate::protocol::title_item_used`).
pub(crate) const ON_SUCCESS: &str = "OnSuccess";
/// See [`ON_SUCCESS`].
pub(crate) const ON_FAILURE: &str = "OnFailure";
/// The dragon soul component 0x25A's index, the component a soul's [`CONSUME`] and its
/// `OnConsumed` name (FACT, the client class `0x140249bd0`; OBSERVED 4 of 4).
pub const DRAGON_SOUL_COMPONENT_ID: u32 = 301;
/// What a stash drew, `(string, int)` on its collectable component, which the prompt of the
/// [`ON_CONSUMED`] after it shows (FACT the handler; the order
/// INFERRED).
pub(crate) const SET_RANDOM_COLLECTABLE_NAME: &str = "SetRandomCollectableName";
/// The Chaos Coin's component 0x212's index, 265 (FACT, the component schema; the install's two
/// Chaos Coins, `item/unlocker/chaos` and `chaos_notrade`, alone hold it), the component its
/// [`CONSUME`] names (INFERRED, as a dragon soul's on its own component; no capture holds one).
pub const CHAOS_COIN_COMPONENT_ID: u32 = 265;
/// The collectable component 0x1BE's index, field 4 of [`CONSUME`] (FACT, `FUN_140249cd0`). The
/// set's `Consume` is another component's.
pub const COLLECTABLE_COMPONENT_ID: u32 = 223;
/// A 0x31C item's use refused, `(bool already applied, string reason)` (FACT, `FUN_140674630`).
pub(crate) const ON_BLOCKED: &str = "OnBlocked";
/// The consumable component 0x31C's index, field 4 of a ring box's [`ON_CONSUMED`] (OBSERVED 5 of
/// 5, S1) and field 3 of its item RPCs ([`SPAWN_EFFECTS`]).
pub(crate) const CONSUMABLE_COMPONENT_ID: u32 = 398;
/// A coin's pick of its store page, `(string product)`, or an unlocker's grant, `()`, in
/// `ReceiveItemRPCFromClient`'s wrapping on the item's coin or unlocker component (FACT,
/// `FUN_14023eea0`, `FUN_14028deb0`; OBSERVED S1's class coin), answered with `OnGrantComplete`.
pub(crate) const GRANT: &str = "Grant";
/// The coin component's index, 254, half its id ([`COIN_COMPONENT`]).
pub(crate) const COIN_COMPONENT_ID: u32 = (COIN_COMPONENT / 2) as u32;
/// The unlocker component's index, 310, half its id ([`UNLOCKER_COMPONENT`]).
pub(crate) const UNLOCKER_COMPONENT_ID: u32 = (UNLOCKER_COMPONENT / 2) as u32;

/// The client events `crate::world::actions` answers, relays or takes without an answer.
pub const ACTION_EVENTS: [&str; 20] = [
    PING,
    FINISH_PING,
    SET_INPUT,
    BEGIN_JUMP_WITH_ID,
    END_JUMP_WITH_ID,
    DISABLE_WINGS_MOVEMENT,
    ENABLE_WINGS_MOVEMENT,
    SET_CLIENT_MOUNTED,
    HIDE_EQUIPMENT_SLOT,
    BEGIN_OR_QUEUE_INTERACTION,
    END_OR_QUEUE_INTERACTION,
    FINISH_TELEPORT,
    RECEIVE_ITEM_RPC_FROM_CLIENT,
    SET_MODE,
    SET_FIXTURE_QUICK_SLOT_AND_MODE,
    START_EMOTE,
    START_SPECIAL,
    REQUEST_IMMEDIATE_RESPAWN,
    USER_REQUEST_REMOVE_EFFECT,
    RESYNC_RNG,
];

/// A minigame's lobby line, `Waiting (int players short, double auto start, bool)` on each
/// player's own entity: "Waiting for {0} more players... auto starting in {1}" (OBSERVED every
/// 5 s, the count the capacity less the players in, the start on the world's clock; INFERRED
/// the text, `$Scorecard_WaitingForPlayers_AutoStart`).
pub const WAITING: &str = "Waiting";
/// A minigame's "GET READY", on each player's own entity (OBSERVED, just after the lobby).
pub const ANNOUNCE_PREPARE: &str = "AnnouncePrepare";
/// A minigame's countdown number, `UpdateCountdown (int)` on each player's own entity
/// (OBSERVED: 3, 2, 1 a second apart).
pub const UPDATE_COUNTDOWN: &str = "UpdateCountdown";
/// A minigame's player at its spawn, on that player's entity, to every player (OBSERVED).
pub const PLAYER_SPAWNED: &str = "PlayerSpawned";
/// A minigame's "BEGIN!", on each player's entity, to every player (OBSERVED).
pub const BEGIN_GAME: &str = "BeginGame";
/// A minigame's 30 s left, on each player's own entity (OBSERVED).
pub const TIME_WARNING: &str = "TimeWarning";
/// A minigame's end, `TeamVictory (int64 team)` on each player's entity, to every player
/// (OBSERVED).
pub const TEAM_VICTORY: &str = "TeamVictory";
/// Field 4 of the minigame announcer's events: its component on the player's entity, 0x2B2's
/// index (FACT, the set's component of `Waiting`).
pub const ANNOUNCER_COMPONENT_ID: u32 = component(WAITING);
/// A minigame's clock, `SyncTimer (int timer, double world time)` on the scoreboard service
/// (OBSERVED about every second while the game runs).
pub const SYNC_TIMER: &str = "SyncTimer";
/// `SetShowFlagScores (bool)` on the scoreboard service (OBSERVED false at a coin game's join).
pub const SET_SHOW_FLAG_SCORES: &str = "SetShowFlagScores";
/// Field 4 of the scoreboard's events: 335, its index (OBSERVED; the set gives the events no one
/// component).
pub const SCOREBOARD_COMPONENT_ID: u32 = 335;
/// `SetStatRescaler (int)` on the own player: 2 makes the client read the minigame's stat ranges
/// (OBSERVED 2 at a coin game's join; FACT `FUN_14081cb20` loads
/// `prefabs/pvp/data/stats/minigame_statranges`).
pub const SET_STAT_RESCALER: &str = "SetStatRescaler";
/// Field 4 of `SetStatRescaler` (FACT, the set's component).
pub const STAT_RESCALER_COMPONENT_ID: u32 = component(SET_STAT_RESCALER);
/// A PvP match's winner, `IndividualVictory (int64)` on the announcer (FACT the event).
pub const INDIVIDUAL_VICTORY: &str = "IndividualVictory";
/// The match's line on the announcer, `SendInfo (string)` (OBSERVED twice in a coin game, at the
/// prepare and the spawn, its text redacted; FACT no handler in the client, so its 345 the
/// capture's).
pub const SEND_INFO: &str = "SendInfo";
/// `ResetParticles ()` on a player's PvP state 0x248 (OBSERVED once per player at a coin game's
/// prepare).
pub const RESET_PARTICLES: &str = "ResetParticles";
/// `SetDyingVFX (bool)` on a player's death effects 0x40: whether its death shatters it (FACT the
/// field; OBSERVED false at a coin game's join, lobby end and end, true at its spawn).
pub const SET_DYING_VFX: &str = "SetDyingVFX";
/// Field 4 of `SetDyingVFX` (FACT).
pub const DYING_VFX_COMPONENT_ID: u32 = component(SET_DYING_VFX);
/// `ShowDeathUI (bool)` on the own player: whether a death shows the death screen (OBSERVED
/// beside each `SetDyingVFX` of a coin game, on the own player alone).
pub const SHOW_DEATH_UI: &str = "ShowDeathUI";
/// Field 4 of `ShowDeathUI` (FACT).
pub const DEATH_UI_COMPONENT_ID: u32 = component(SHOW_DEATH_UI);
/// Field 4 of `ResetParticles` (FACT, 0x248's index).
pub const PVP_STATE_COMPONENT_ID: u32 = component(RESET_PARTICLES);

// The client's own flags and its relays (`crate::world::host`'s `prefs` module)

/// A tutorial step's flag, `SetTriggeredByIndex (int index, bool on)` on the own 0x1FE: bit `index`
/// of its int64 f0 (FACT, `FUN_1407b5f40`; OBSERVED na 1, index 1, answered by the own 0x1FE
/// `{0: mask}` 105 ms later).
pub const SET_TRIGGERED_BY_INDEX: &str = "SetTriggeredByIndex";
/// Field 4 of [`SET_TRIGGERED_BY_INDEX`]: 255, the tutorial component 0x1FE (OBSERVED na).
pub const TUTORIAL_COMPONENT_ID: u32 = 255;
/// The story popup of a `tutorialstory` step was shown, `()` on the own 0x23A (OBSERVED na 1,
/// with no such step held: nothing answered): it moves the step (`host`'s `adventures`).
pub const SEND_TUTORIAL_STORY_POPUP_SHOWN: &str = "SendTutorialStoryPopupShown";
/// A `bomberroyale` step shown without the Bomber Royale how-to, `()` on the own 0x23A (FACT, its
/// sender `0x1403c23d0`, from the tick `FUN_1403c28e0`): it moves the step.
pub const SEND_TUTORIAL_BOMBER_ROYALE_SHOWN: &str = "SendTutorialBomberRoyaleShown";
/// A flagged achievement, `SetFlaggedAchievement (int n)`: bit `n` of the entity's s1 f22, an
/// owner-only int64 (FACT, `FUN_1408d0a70`); no component (FACT, the schema set).
pub const SET_FLAGGED_ACHIEVEMENT: &str = "SetFlaggedAchievement";
/// Weapons shown while mounted, `SetWeaponsVisible (bool)` on the own 0xA2: its f3 (FACT,
/// `FUN_140771150`, `FUN_140771b00`).
pub const SET_WEAPONS_VISIBLE: &str = "SetWeaponsVisible";
/// Field 4 of [`SET_WEAPONS_VISIBLE`]: 81, the mount state 0xA2.
pub const MOUNT_STATE_COMPONENT_ID: u32 = component(SET_WEAPONS_VISIBLE);
/// A special animation, `StartSpecial (string anim, bool)` on the own 0x58 (FACT, its sender
/// `0x14027a570`; the epic pose's `/pose` among them).
pub const START_SPECIAL: &str = "StartSpecial";
/// How the others see a [`START_SPECIAL`]: `StartClientSpecial (string, bool)` on the player's
/// 0x58 (FACT, the authority's sender).
pub const START_CLIENT_SPECIAL: &str = "StartClientSpecial";
/// A jump the authority saw end on the ground before its `EndJumpWithId`, `(i64 jump)`, no field 4,
/// to the jumper and the others (OBSERVED 87: aw 53, na 27, cl 7).
pub const LANDED_JUMP_WITH_ID: &str = "LandedJumpWithId";
/// A glide's end, `Deactivate ()` on the player's gliding 0x1EA, to the others (OBSERVED 59).
pub const DEACTIVATE: &str = "Deactivate";
/// Field 4 of a glide's [`DEACTIVATE`]: 245, the gliding component 0x1EA (OBSERVED 58 of 59).
pub const GLIDING_COMPONENT_ID: u32 = 245;
/// The authority's correction of its player, `Correct (f64 client time, vec3f position, vec3f
/// velocity)` on the own entity, field 4 = 28 (OBSERVED aw 2, 35 bytes; the exe's sender lists the
/// first two).
pub const CORRECT: &str = "Correct";
/// The forge's selected slot let go, `ResetUpgradeSlot ()` on the own 0x372 (OBSERVED na 1, the
/// own 0x372 `{0: -1}` 117 ms later).
pub const RESET_UPGRADE_SLOT: &str = "ResetUpgradeSlot";
/// An item's downgrade, `DowngradeItem (int, int, i64)` on the own 0x372 (FACT, its sender; no
/// capture, and what the authority does with it UNKNOWN).
pub const DOWNGRADE_ITEM: &str = "DowngradeItem";
/// Field 4 of the 0x372 events: 441.
pub const UPGRADE_SLOT_COMPONENT_ID: u32 = component(RESET_UPGRADE_SLOT);
/// The item upgrade slot's wire id, twice [`UPGRADE_SLOT_COMPONENT_ID`].
pub const UPGRADE_SLOT_WIRE: u64 = 2 * UPGRADE_SLOT_COMPONENT_ID as u64;
/// The barbershop's head pick, `SetHead (int)`, and its change mark, `SetDirty ()`, on the own
/// 0xDC (FACT, the from-client handler `0x140667270`; no capture).
pub const HEAD_LEFTOVERS: [&str; 2] = ["SetHead", "SetDirty"];
/// The client's debug switches it may send (FACT, their senders): no player's to set.
pub const DEBUG_EVENTS: [&str; 3] = ["SetDrawInteractorDebug", "DebugWings", "SetAdvanceAnim"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_class_matches_p1s_bytes() {
        // msg §1.11: SetClass with params (int 11, uint 0) encodes as 00 16 02 00.
        assert_eq!(set_class_params(11), [0x00, 0x16, 0x02, 0x00]);
        let params = parse_params(&[0x00, 0x16, 0x02, 0x00]).unwrap();
        assert_eq!(params, [Param::Int(11), Param::Uint(0)]);
        assert_eq!(set_class_number(&params), Some(11));
        assert_eq!(set_class_number(&[Param::Uint(3)]), Some(3));
        assert_eq!(set_class_number(&[Param::Int64(-2)]), Some(-2));
        assert_eq!(set_class_number(&[Param::F32(1.0)]), None);
        assert_eq!(set_class_number(&[]), None);
        assert_eq!(set_class_number(&[Param::Uint(u64::MAX)]), None);
    }

    #[test]
    fn deconstruct_and_damage_blocks_keep_their_bytes() {
        // The wire forms of s7-net-events section 3.1 through the shared codec, whose own tests
        // are in libretrv-codec: Deconstruct's (list[int], list[int], i64) and DamageBlocks' payload
        // (list[vec3]).
        let mut deconstruct = vec![0x16, 0x02, 0x01, 0x00, 0x0a, 0x16, 0x02, 0x01, 0x00, 0x06];
        deconstruct.push(0x06);
        deconstruct.extend(70_000i64.to_le_bytes());
        let params = [
            Param::List(vec![Param::Int(5)]),
            Param::List(vec![Param::Int(3)]),
            Param::Int64(70_000),
        ];
        assert_eq!(parse_params(&deconstruct).unwrap(), params);
        assert_eq!(encode_params(&params), deconstruct);
        let damage = [0x16, 0x02, 0x01, 0x10, 0x80, 0x01, 0xa0, 0x01, 0x81, 0x01];
        let params = [Param::List(vec![Param::Vec3([64, 80, -65])])];
        assert_eq!(parse_params(&damage).unwrap(), params);
        assert_eq!(encode_params(&params), damage);
        assert_eq!(describe_kinds(&damage), "list[vec3]");
    }

    #[test]
    fn field_4_components_are_the_sets() {
        // The constants taken from exe-103-457 match S7's catalogue.
        let generated = [
            (SET_CLASS, SET_CLASS_CONSTANT, 10),
            (MOVEMENT_UPDATE, MOVEMENT_CONSTANT, 28),
            (FINISH_PING, PING_COMPONENT, 84),
            (
                RECEIVE_WORLD_TIME_SYNCHRONIZATION,
                WORLD_TIME_COMPONENT,
                359,
            ),
            (SET_INPUT, component(SET_INPUT), 18),
            (DISABLE_WINGS_MOVEMENT, WINGS_COMPONENT, 294),
            (HIDE_EQUIPMENT_SLOT, component(HIDE_EQUIPMENT_SLOT), 66),
            (SET_ROTATION_LOCAL, TRANSFORM_COMPONENT_ID, 23),
            (SET_MODE, component(SET_MODE), 47),
            (
                SET_FIXTURE_QUICK_SLOT_AND_MODE,
                component(SET_FIXTURE_QUICK_SLOT_AND_MODE),
                47,
            ),
            (SET_CLIENT_MOUNTED, component(SET_CLIENT_MOUNTED), 81),
        ];
        for (name, constant, literal) in generated {
            assert_eq!(net_events::component(name), Some(literal), "{name}");
            assert_eq!(constant, literal, "{name}");
        }
        // The events whose field 4 shares a constant with one above.
        for name in [
            PLAY_INIT_SOUND,
            ON_CLASS_CHANGE_COMPLETE,
            ON_SUBCLASS_CHANGE_COMPLETE,
        ] {
            assert_eq!(
                net_events::component(name),
                Some(SET_CLASS_CONSTANT),
                "{name}"
            );
        }
        assert_eq!(net_events::component(CONFIRM), Some(MOVEMENT_CONSTANT));
        assert_eq!(
            net_events::component(ENABLE_WINGS_MOVEMENT),
            Some(WINGS_COMPONENT)
        );
        assert_eq!(
            net_events::component(EQUIP_ITEM),
            Some(component(HIDE_EQUIPMENT_SLOT))
        );
        assert_eq!(
            net_events::component(SET_VELOCITY),
            Some(TRANSFORM_COMPONENT_ID)
        );
        assert_eq!(
            net_events::component("SetQuickSlot"),
            Some(component(SET_MODE))
        );
        // The events the set gives no component, which keep the values S7 or a golden showed.
        for name in [PING, COOLDOWN_COMPLETE, RECEIVE_EFFECT_RPC, APPLY_EFFECTS] {
            assert_eq!(net_events::component(name), None, "{name}");
        }
        assert_eq!(
            (PING_COMPONENT, COOLDOWN_COMPONENT_ID, EFFECTS_COMPONENT_ID),
            (84, 137, 129)
        );
        assert_eq!(APPLY_EFFECTS_COMPONENT_ID, 399);
        // crate::protocol names more, and those the set gives a component agree with it.
        for (name, constant) in [
            (SET_HEALTH_LOCAL, crate::protocol::HEALTH_COMPONENT_ID),
            (DAMAGE_RECEIVED, crate::protocol::HEALTH_COMPONENT_ID),
            (ON_DAMAGE_DEALT, crate::protocol::HEALTH_COMPONENT_ID),
            (QUEUE_COMBAT_TEXT, crate::protocol::COMBAT_TEXT_COMPONENT_ID),
            (
                SET_COMBAT_ENERGY_LOCAL,
                crate::protocol::HEALTH_COMPONENT_ID,
            ),
            (SET_NCHARGE_LOCAL, crate::protocol::HEALTH_COMPONENT_ID),
            (SET_HIT_INVINCIBILITY, crate::protocol::HEALTH_COMPONENT_ID),
            (CANCEL_FISHING, crate::protocol::FISHING_COMPONENT_ID),
            (SPAWNED_LURE, crate::protocol::FISHING_COMPONENT_ID),
            (SPAWNED_LOOT, crate::protocol::FISHING_COMPONENT_ID),
            (ADD_EXTERNAL_VELOCITY_LOCAL, TRANSFORM_COMPONENT_ID),
            (
                crate::world::shop::REQUEST_PRODUCT_LIST,
                crate::protocol::STORE_COMPONENT_ID,
            ),
            (
                crate::world::shop::HANDLE_PRODUCT_BOOK_RESPONSE,
                crate::protocol::STORE_COMPONENT_ID,
            ),
        ] {
            assert_eq!(net_events::component(name), Some(constant), "{name}");
        }
        assert_eq!(net_events::component(PLAY_DYING_EFFECTS), None);
    }

    #[test]
    fn movement_updates_read_in_the_official_layout() {
        let update = MovementUpdate {
            position: [61.5, 85.001, 64.5],
            velocity: [0.0, -9.8, 0.0],
            time: 110_000.125,
            interval: 0.205,
        };
        let blob = movement_update_params(&update);
        // Four parameters taking 40 bytes, as in S1 (section 3.1).
        assert_eq!(blob.len(), 40);
        let params = parse_params(&blob).unwrap();
        assert_eq!(movement_update(&params), Some(update));
        assert_eq!(movement_update(&params[..3]), None);
        assert_eq!(movement_update(&[Param::Int(1)]), None);
        // A kind-9 quaternion (SetRotationLocal) reads as one: first byte 0x12, 16 bytes.
        let quaternion = encode_params(&[Param::Quat([0.0, 0.707, 0.0, 0.707])]);
        assert_eq!((quaternion[0], quaternion.len()), (0x12, 17));
        assert_eq!(
            parse_params(&quaternion).unwrap(),
            [Param::Quat([0.0, 0.707, 0.0, 0.707])]
        );
    }
}

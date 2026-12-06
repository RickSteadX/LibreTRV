//! Net events: the `WORLD_NET_EVENT`s trvd sends, the answers to movement and to a class
//! switch, and those of the game actions and of mobs and combat.
//!
//! # Game actions
//!
//! What trvd sends when a player acts in game, to the player and to the others
//! (docs/research/s7-net-events.md for the wire forms, sections 5 to 8 and 15;
//! docs/research/s7-action-content.md for the game data behind them). `crate::world::actions`
//! decides when each goes out, and its module docs list what answers what.
//!
//! Every event is `WORLD_NET_EVENT {0: actor (wire 3), 1: params, 2: name, 4: component id}`, where
//! field 4 is the id of the actor's component that handles the event, the component's type halved,
//! and is left out when the event acts on the entity itself (OBSERVED, s7-net-events section 3.2).
//! A component delta travels in `WORLD_ENTITY_UPDATE {0: entity, 1: components}`, each component
//! `[uleb type][uleb body length][body ending 1e]` in the binfab grammar, a field missing from a
//! delta being unchanged (OBSERVED, section 3.3). The tests of these builders are in
//! `crate::world::actions`.
//!
//! # Mobs and combat
//!
//! What trvd sends while a spawned mob moves and fights, and when players and mobs hit each other
//! (libretrv-world decides what happens and when, `Registry::tick` and `Registry::strike`;
//! `crate::world::host` encodes its events, to whom and with which
//! delivery). The forms are those the official server used: docs/research/s8-mob-motion.md for
//! motion and AI state, docs/research/s8-combat.md for hits on mobs and their deaths, and
//! docs/research/s8-mob-attacks.md for hits on players and their health. In every official frame
//! the net events come before the entity updates (OBSERVED, 46,732 of 46,732 frames), and the
//! frames these builders make keep that order.

use std::time::Duration;

use bytes::Bytes;
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Blob, Message, RawField, RawMessage, RawValue};

use super::entities::{
    ally_pace, entity_update, mob_locomotion, mob_motion_component, mob_position, yaw_quaternion,
};
use libretrv_entity::{Delta, Obj, UpdateBuilder, Val};
use libretrv_world::loot_tags::Found;
use libretrv_world::lootbox::Reward;
use libretrv_world::progress::Track;

use crate::world::net_event::{self, Param};

/// A `WORLD_NET_EVENT {0: actor, 1: params, 2: name, 4: constant}` from the server, the actor
/// as a wire-3 varint whatever its value (the only form P1 reads there, section 3.2).
#[must_use]
pub fn net_event_message(actor: u64, name: &str, params: &[Param], constant: u32) -> RawMessage {
    let event = wire::WorldNetEvent {
        entity_id: actor,
        params: Blob::new("NetEventParams", net_event::encode_params(params)),
        event_name: name.to_owned(),
        event_constant: Some(constant),
        ..wire::WorldNetEvent::default()
    };
    let mut message = event.to_raw();
    for field in &mut message.fields {
        if field.num == 0 {
            *field = RawField::new(0, RawValue::Varint(actor));
        }
    }
    message
}

/// `OnSwapFavoriteFail (int kind)` on the player `entity`'s collections 0x1BC (index 222): its
/// favourites of `kind` did not trade places (FACT, `FUN_1406511a0`).
#[must_use]
pub(crate) fn swap_favorite_failed(entity: u64, kind: i64) -> RawMessage {
    let kind = Param::Int(kind);
    net_event_message(
        entity,
        net_event::ON_SWAP_FAVORITE_FAIL,
        &[kind],
        COLLECTIONS_INDEX,
    )
}

/// The update of the player `entity`'s collections 0x1BC that gives its kind `kind`'s favourites,
/// `keys` by position, whole: the kind object's f2 alone
/// ([`crate::world::content::favorites_map`]).
///
/// # Errors
///
/// When `kind` has no field or the schema refuses the delta, a bug.
pub(crate) fn favorites_update(
    entity: u64,
    kind: i64,
    keys: &std::collections::BTreeMap<u64, String>,
) -> Result<RawMessage, libretrv_entity::BuildError> {
    let mut delta = Delta::new(COLLECTIONS)?;
    if let Some(field) = crate::world::content::collection_field(kind) {
        let object = Obj::new().with(2, crate::world::content::favorites_map(keys));
        delta.set(field, Val::Obj(object))?;
    }
    let mut update = UpdateBuilder::new();
    update.push_delta(&delta);
    Ok(entity_update(entity, &[update.bytes()]))
}

/// The collections component, 0x1BC.
const COLLECTIONS: u64 = 0x1bc;

/// The collections component's index, a net event's field 4 there (FACT, the component table).
const COLLECTIONS_INDEX: u32 = 222;

/// `SetEffectivePrivilegeLevel (int)` on the player `entity`, without field 4 (OBSERVED: the
/// official entry's, s7-net-events.md); the client sets the effective privilege level from it.
#[must_use]
pub fn privilege_event(entity: u64, privilege: i64) -> RawMessage {
    let event = wire::WorldNetEvent {
        entity_id: entity,
        params: Blob::new(
            "NetEventParams",
            net_event::encode_params(&[Param::Int(privilege)]),
        ),
        event_name: "SetEffectivePrivilegeLevel".to_owned(),
        event_constant: None,
        ..wire::WorldNetEvent::default()
    };
    let mut message = event.to_raw();
    for field in &mut message.fields {
        if field.num == 0 {
            *field = RawField::new(0, RawValue::Varint(entity));
        }
    }
    message
}

/// `Confirm`, the server's answer to each `MovementUpdate`, to the mover only:
/// `WORLD_NET_EVENT {0: mover, 1: (f64 time), 2: "Confirm", 4: 28}`, repeating the
/// `MovementUpdate`'s time (OBSERVED: all 11,561 of S1, 35 bytes each; s1-gameplay-messages
/// section 3.1).
#[must_use]
pub fn confirm_event(mover: u64, time: f64) -> RawMessage {
    net_event_message(
        mover,
        net_event::CONFIRM,
        &[Param::F64(time)],
        net_event::MOVEMENT_CONSTANT,
    )
}

/// The server's answer to a class switch, to the switcher only, all on its own entity with field
/// 4 = 10: `PlayInitSound(int class)`, `OnClassChangeComplete()`, then
/// [`subclass_reply`] of the new class's subclass, -1 for none (OBSERVED: 90 to 160 ms after each
/// `SetClass`, 34, 40 and 45 bytes, s1-gameplay-messages section 4.3; the subclass int f8[new
/// class] in 11 of 11 switches of the goldens, FACT `FUN_1406469c0`).
#[must_use]
pub fn class_switch_reply(entity: u64, class: i64, subclass: i64) -> Vec<RawMessage> {
    let constant = net_event::SET_CLASS_CONSTANT;
    vec![
        net_event_message(
            entity,
            net_event::PLAY_INIT_SOUND,
            &[Param::Int(class)],
            constant,
        ),
        net_event_message(entity, net_event::ON_CLASS_CHANGE_COMPLETE, &[], constant),
        subclass_reply(entity, subclass),
    ]
}

/// `OnSubclassChangeComplete (int subclass)` on `entity`, field 4 = 10: the client plays the named
/// class's subclass particle and sound, none for -1, and clears the input bit it set when it sent
/// `SetSubclass` (FACT, `FUN_14021c460`). trvd answers a refused `SetSubclass` with -1 (ours: the
/// official server sends nothing, its client's own checks stopping most refusals first).
#[must_use]
pub fn subclass_reply(entity: u64, subclass: i64) -> RawMessage {
    net_event_message(
        entity,
        net_event::ON_SUBCLASS_CHANGE_COMPLETE,
        &[Param::Int(subclass)],
        net_event::SET_CLASS_CONSTANT,
    )
}

/// A server net event with field 4 = `component`, the field left out when it is 0, as the official
/// encoder leaves out every zero (OBSERVED, s7-net-events section 3.2).
pub(super) fn action_event(actor: u64, name: &str, params: &[Param], component: u32) -> RawMessage {
    let mut message = net_event_message(actor, name, params, component);
    if component == 0 {
        message.fields.retain(|field| field.num != 4);
    }
    message
}

/// The answer to the client's world `Ping (f64 client time, f64 0.0)`: `{0: own, 1: (f64 client
/// time, f64 world time), 2: "Ping", 4: 84}`, 41 B with a three-byte entity id, which the client
/// closes with `FinishPing`.
///
/// OBSERVED form, one answer per ping about 109 ms after it (s7-net-events section 5.1). The
/// official first value is the client's time minus 15 to 22 ms, for a reason UNKNOWN; trvd
/// echoes the client's time and answers at once (INFERRED, section 15 item 2). The second value is
/// the world clock of the player's instance (`crate::world::actions`); the official one runs at
/// the same rate on an epoch the capture cannot tell.
#[must_use]
pub fn ping_answer(own: u64, client_time: f64, world_time: f64) -> RawMessage {
    action_event(
        own,
        net_event::PING,
        &[Param::F64(client_time), Param::F64(world_time)],
        net_event::PING_COMPONENT,
    )
}

/// The actor of `ReceiveWorldTimeSynchronization`: entity 12, the world service the official
/// `WORLD_SERVICE_STATE` names `worldhealthservice` (OBSERVED, s7-net-events section 5.2).
const WORLD_SERVICE_ENTITY: u64 = 12;

/// How often the world clock is sent again: every 60.0 s (OBSERVED, p10 59.98 s, p90 61.51 s;
/// s7-net-events section 5.2). The default of `timeouts.world_time_sync`.
pub const WORLD_TIME_SYNC_PERIOD: Duration = Duration::from_secs(60);

/// `ReceiveWorldTimeSynchronization {0: 12, 1: (f64 world seconds), 4: 359}`, 58 B: the world
/// clock that `MovementUpdate` and `Confirm` carry (OBSERVED, s7-net-events section 5.2).
#[must_use]
pub fn world_time_sync(world_time: f64) -> RawMessage {
    action_event(
        WORLD_SERVICE_ENTITY,
        net_event::RECEIVE_WORLD_TIME_SYNCHRONIZATION,
        &[Param::F64(world_time)],
        net_event::WORLD_TIME_COMPONENT,
    )
}

/// `CooldownComplete {0: own, 1: (string path, string vfx, string sound), 4: 137}`: the item's
/// cooldown ended, the path being the one its `BeginOrQueueInteraction` named, to the owner
/// alone; its handler plays the VFX and sound the strings name (FACT, `FUN_14065c810` →
/// `FUN_14065c340`; OBSERVED, both empty but for iceward's, s7-net-events section 8 and
/// abilities-icemage.md section 3.5).
#[must_use]
pub fn cooldown_complete(own: u64, path: Bytes, vfx: &str, sound: &str) -> RawMessage {
    action_event(
        own,
        net_event::COOLDOWN_COMPLETE,
        &[Param::text(path), Param::text(vfx), Param::text(sound)],
        net_event::COOLDOWN_COMPONENT_ID,
    )
}

/// `ReceiveItemRPC {0: shooter, 1: (i64 item, "SetAimDirection", int 273, string (vec3f
/// aim)·00), 4: 202}`: a launcher's shot as the others see it, in its projectile's frame, the aim
/// the shooter's `SetProjectileOrigin` sent, the bar 0x194 handling it (OBSERVED 2 of 2,
/// docs/research/strikes.md section 7; FACT `FUN_14065a870` relays it unlifted).
#[must_use]
pub fn aim_direction(shooter: u64, item: i64, aim: [f32; 3]) -> RawMessage {
    let mut payload = net_event::encode_params(&[Param::Vec3f(aim)]);
    payload.push(0x00);
    let params = [
        Param::Int64(item),
        Param::text(net_event::SET_AIM_DIRECTION),
        Param::Int(net_event::LAUNCHER_COMPONENT),
        Param::text(payload),
    ];
    let bar = libretrv_world::inventory::ContainerKind::Bar.index();
    action_event(shooter, crate::world::shop::RECEIVE_ITEM_RPC, &params, bar)
}

/// `ReceiveItemRPC {0: own, 1: (i64 picker, "SetActiveInteractable", int 232, string (string
/// path)·00), 4: 202}`: the tier item, by `path`, that the fuel picker `picker` on the bar 0x194
/// plays, "" for none, to its owner (FACT `FUN_1406dd2c0` sends it in mode 1; ours the form, a
/// launcher's ([`aim_direction`])).
#[must_use]
pub fn active_interactable(own: u64, picker: u64, path: &str) -> RawMessage {
    let mut payload = net_event::encode_params(&[Param::text(path.as_bytes().to_vec())]);
    payload.push(0x00);
    let params = [
        // The id's eight bytes as they are.
        Param::Int64(picker as i64),
        Param::text(net_event::SET_ACTIVE_INTERACTABLE),
        Param::Int(net_event::FUEL_PICK_COMPONENT),
        Param::text(payload),
    ];
    let bar = libretrv_world::inventory::ContainerKind::Bar.index();
    action_event(own, crate::world::shop::RECEIVE_ITEM_RPC, &params, bar)
}

/// `ReceiveItemRPC {0: player, 1: (i64 item, "SetPositionTarget", int 60, string (vec3f target,
/// vec3f position)·00), 4: 202}`: a player's teleport 0x78 on its ability `item` as the others see
/// it, the two as its client sent them, field 4 the bar 0x194 (FACT `FUN_14075cb10` relays them in
/// mode 2; OBSERVED 10 in the goldens; ours the field 4, a launcher's ([`aim_direction`])).
#[must_use]
pub fn dash_aim(player: u64, item: u64, target: [f32; 3], position: [f32; 3]) -> RawMessage {
    let aim = [Param::Vec3f(target), Param::Vec3f(position)];
    let bar = libretrv_world::inventory::ContainerKind::Bar.index();
    leap_rpc((player, bar), item, net_event::SET_POSITION_TARGET, &aim)
}

/// `ReceiveItemRPC {0: player, 1: (i64 item, "SetLeapVelocity", int 60, string (vec3f
/// velocity)·00), 4: 202}`: a player's leap 0x78 on its ability `item` as the others see it jump,
/// field 4 the bar 0x194, as [`dash_aim`]'s (FACT `FUN_14075c980` sends it in mode 2).
#[must_use]
pub fn dash_leap(player: u64, item: u64, velocity: [f32; 3]) -> RawMessage {
    let bar = libretrv_world::inventory::ContainerKind::Bar.index();
    let velocity = [Param::Vec3f(velocity)];
    leap_rpc((player, bar), item, net_event::SET_LEAP_VELOCITY, &velocity)
}

/// `ReceiveItemRPC {0: mob, 1: (i64 item, "SetLeapVelocity", int 60, string (vec3f velocity)·00),
/// 4: 11}`: the item RPC of a mob's leap 0x78 on its ability `item`, which its ability slots 0x16
/// hold (FACT the RPC; OBSERVED 103-463 capture, the Dreadnought's 4 of 4 jumps in this
/// form).
#[must_use]
pub fn leap_velocity(mob: u64, item: u64, velocity: [f32; 3]) -> RawMessage {
    leap_rpc(
        (mob, net_event::MOB_SLOTS_COMPONENT_ID),
        item,
        net_event::SET_LEAP_VELOCITY,
        &[Param::Vec3f(velocity)],
    )
}

/// The item RPC `rpc` with `params` of a 0x78 ([`leap_velocity`]) on `actor`, field 4 `container`.
fn leap_rpc((actor, container): (u64, u32), item: u64, rpc: &str, params: &[Param]) -> RawMessage {
    let mut payload = net_event::encode_params(params);
    payload.push(0x00);
    let params = [
        Param::Int64(i64::try_from(item).unwrap_or(0)),
        Param::text(rpc),
        Param::Int(i64::from(net_event::LEAP_COMPONENT)),
        Param::text(payload),
    ];
    action_event(
        actor,
        crate::world::shop::RECEIVE_ITEM_RPC,
        &params,
        container,
    )
}

/// `CancelInteractionRPC {0: player, 1: (i64 counter)}`, no field 4, 46 B: the server ends the
/// interaction the counter names, to the player and the others (OBSERVED, s7-net-events section
/// 7.2); trvd sends it for every subject it does not serve (INFERRED a refusal).
#[must_use]
pub fn cancel_interaction(player: u64, counter: i64) -> RawMessage {
    action_event(
        player,
        net_event::CANCEL_INTERACTION_RPC,
        &[Param::Int64(counter)],
        0,
    )
}

/// `OnDeconstructFailed {0: own, 1: (int collected, bool unknown, bool full), 4: 266}`: items of a
/// `Deconstruct` were not collected; the window rebuilds its list and says "full", else
/// "unknown", else "does not Loot Collect into anything" (FACT, `FUN_140249380`,
/// `FUN_1402495c0`; no refusal OBSERVED).
#[must_use]
pub fn deconstruct_failed(own: u64, collected: i64, unknown: bool, full: bool) -> RawMessage {
    let flag = |set: bool| Param::Uint(u64::from(set));
    action_event(
        own,
        net_event::ON_DECONSTRUCT_FAILED,
        &[Param::Int(collected), flag(unknown), flag(full)],
        net_event::DECONSTRUCT_COMPONENT_ID,
    )
}

/// `OnBuyBackFailed {0: own, 1: (int bought), 4: 266}`: records of a `BuyBack` were not bought
/// back; the window rebuilds its list and says so (FACT, `FUN_1402494b0`; none OBSERVED).
#[must_use]
pub fn buy_back_failed(own: u64, bought: i64) -> RawMessage {
    action_event(
        own,
        net_event::ON_BUY_BACK_FAILED,
        &[Param::Int(bought)],
        net_event::DECONSTRUCT_COMPONENT_ID,
    )
}

/// `ReceiveItemRPC (gem, "OnUpgradeFinished", 361, (int result))` on the container holding the gem
/// ([`super::store::item_rpc_reply`]): what came of its upgrade, which the gem windows show (FACT,
/// 0x2D2's handler; OBSERVED S1, `(int 2)` with field 4 364, before the upgrade's update).
#[must_use]
pub fn upgrade_finished(own: u64, container: u32, item: u64, result: i64) -> RawMessage {
    super::store::item_rpc_reply(
        own,
        container,
        i64::try_from(item).unwrap_or(i64::MAX),
        net_event::ON_UPGRADE_FINISHED,
        net_event::GEM_COMPONENT_ID.into(),
        &[Param::Int(result)],
    )
}

/// `ReceiveItemRPC (box, "OnUpgradeFinished", 241, (uint 0, "", 0, 0, 0, 0))` on the container
/// holding the box ([`super::store::item_rpc_reply`]): a LOOT BOX window's open refused (FACT,
/// `FUN_1406ef820`; FACT the message it shows; its 0 INFERRED against the 2 of every open
/// OBSERVED).
#[must_use]
pub fn lockbox_refused(own: u64, container: u32, item: u64) -> RawMessage {
    let zeros = [0; 4].map(Param::Int);
    let refused = [Param::Uint(0), Param::text("")].into_iter().chain(zeros);
    lockbox_finished(own, container, item, &refused.collect::<Vec<_>>())
}

/// `ReceiveItemRPC (box, "OnUpgradeFinished", 241, (uint 2, prefab, count, tier, rarity,
/// quality))` on the container that held the box ([`lockbox_refused`]): what a LOOT BOX window's
/// open gave, which the window shows, its words by the tier (OBSERVED 44 of 44 with
/// [`super::GRANT_COMPLETE_STATUS`]).
#[must_use]
pub fn lockbox_opened(own: u64, container: u32, item: u64, reward: &Reward) -> RawMessage {
    let opened = [
        Param::Uint(super::GRANT_COMPLETE_STATUS),
        Param::text(reward.prefab.as_str()),
        Param::Int(reward.count.into()),
        Param::Int(reward.tier),
        Param::Int(reward.rarity),
        Param::Int(reward.quality),
    ];
    lockbox_finished(own, container, item, &opened)
}

fn lockbox_finished(own: u64, container: u32, item: u64, values: &[Param]) -> RawMessage {
    super::store::item_rpc_reply(
        own,
        container,
        i64::try_from(item).unwrap_or(i64::MAX),
        net_event::ON_UPGRADE_FINISHED,
        net_event::LOCKBOX_COMPONENT_ID.into(),
        values,
    )
}

/// `ReceiveItemRPC (box, "OnConsumed", 398, ()·00)` on the container that held the box
/// ([`super::store::item_rpc_reply`]): a ring box used up (OBSERVED 5 of 5, S1).
#[must_use]
pub fn box_consumed(own: u64, container: u32, item: u64) -> RawMessage {
    super::store::item_rpc_reply(
        own,
        container,
        i64::try_from(item).unwrap_or(i64::MAX),
        net_event::ON_CONSUMED,
        net_event::CONSUMABLE_COMPONENT_ID.into(),
        &[],
    )
}

/// The registry index of an experience coin's component 0x2E0 (FACT, the registry).
const EXPERIENCE_COIN_COMPONENT_ID: u32 = 368;

/// `ReceiveItemRPC (coin, "OnConsumed", 368, ())` on the container that held an experience coin
/// ([`super::store::item_rpc_reply`]): its 0x2E0 handles `OnConsumed` (FACT `FUN_140676670`); the
/// form is the ring box's (INFERRED, no capture used a coin).
#[must_use]
pub fn experience_coin_consumed(own: u64, container: u32, item: u64) -> RawMessage {
    super::store::item_rpc_reply(
        own,
        container,
        i64::try_from(item).unwrap_or(i64::MAX),
        net_event::ON_CONSUMED,
        EXPERIENCE_COIN_COMPONENT_ID.into(),
        &[],
    )
}

/// The registry index of a title item's component 0x812 (FACT, the registry).
const TITLE_ITEM_COMPONENT_ID: u32 = 1033;

/// `ReceiveItemRPC (item, "OnSuccess", 1033, (i64 own, list[string] titles,
/// "$Title_Consumable_Complete"))` on the container that held the title item `item`: the titles
/// its use gave the own entity `own` (FACT the server's use `FUN_1405e81a0` sends it on the item's
/// component after the take, the client's `FUN_1401646d0` reads the three; the item RPC's form a
/// coin's, INFERRED).
#[must_use]
pub fn title_item_used(own: u64, (container, item): (u32, i64), titles: &[String]) -> RawMessage {
    let titles = titles.iter().map(|title| Param::text(title.as_str()));
    super::store::item_rpc_reply(
        own,
        container,
        item,
        net_event::ON_SUCCESS,
        TITLE_ITEM_COMPONENT_ID.into(),
        &[
            Param::Int64(own.cast_signed()),
            Param::List(titles.collect()),
            Param::text(TITLE_ITEM_DONE),
        ],
    )
}

/// `ReceiveItemRPC (item, "OnFailure", 1033, (i64 own, "$Title_Consumable_Has_All"))`: a title
/// item's use refused, the item kept, its player owning what it gives (FACT `FUN_1405e81a0`; the
/// form as [`title_item_used`]'s).
#[must_use]
pub fn title_item_refused(own: u64, (container, item): (u32, i64)) -> RawMessage {
    super::store::item_rpc_reply(
        own,
        container,
        item,
        net_event::ON_FAILURE,
        TITLE_ITEM_COMPONENT_ID.into(),
        &[
            Param::Int64(own.cast_signed()),
            Param::text(TITLE_ITEM_HAS_ALL),
        ],
    )
}

/// The text of a title item's [`title_item_used`] (FACT, the exe).
const TITLE_ITEM_DONE: &str = "$Title_Consumable_Complete";
/// The text of a title item's [`title_item_refused`] (FACT, the exe).
const TITLE_ITEM_HAS_ALL: &str = "$Title_Consumable_Has_All";

/// `ReceiveItemRPC (item, "OnBlocked", 398, (bool applied, reason))` on the container that holds
/// a 0x31C item ([`super::store::item_rpc_reply`]): its use refused, kept. The client shows a
/// reason that is not empty as it is, else `$Effect_Consumable_Already_Applied` for a true and
/// `$Effect_Consumable_Blocked` ("You cannot use this item at this time.") for a false (FACT,
/// `FUN_140674630`, `FUN_140138e00`); a true travels as `uint` 2 (OBSERVED tf, 2 of 2 Lucky Clover
/// uses again).
#[must_use]
pub fn consumable_blocked(
    own: u64,
    container: u32,
    item: u64,
    applied: bool,
    reason: &str,
) -> RawMessage {
    super::store::item_rpc_reply(
        own,
        container,
        i64::try_from(item).unwrap_or(i64::MAX),
        net_event::ON_BLOCKED,
        net_event::CONSUMABLE_COMPONENT_ID.into(),
        &[
            Param::Uint(if applied { 2 } else { 0 }),
            Param::text(reason),
        ],
    )
}

/// The sound of a ring box's `CooldownComplete`, the one the exe's cooldown start gives an item
/// without the tag `silentcooldown` (FACT, `FUN_14065ccf0`; OBSERVED 5 of 5, S1).
pub const COOLDOWN_SOUND: &str = "$SFX_COOLDOWN";

/// `BeginInteraction {0: player, 1: (i64 subject)}`, no field 4, 42 B: how the others see a
/// `BeginOrQueueInteraction`, without its counter and path (OBSERVED, s7-net-events section 7.4).
#[must_use]
pub fn begin_interaction(player: u64, subject: i64) -> RawMessage {
    action_event(
        player,
        net_event::BEGIN_INTERACTION,
        &[Param::Int64(subject)],
        0,
    )
}

/// `EndInteraction {0: player, 1: ()}`, no field 4, 31 B: how the others see an
/// `EndOrQueueInteraction` (OBSERVED, s7-net-events section 7.4).
#[must_use]
pub fn end_interaction(player: u64) -> RawMessage {
    action_event(player, net_event::END_INTERACTION, &[], 0)
}

/// `DisableWingsMovement {}` (294, 40 B) and `BeginJumpWithId (i64 jump)` (no field 4, 41 B), to
/// share one frame: how the others see a jump, with the jumper's own counter (OBSERVED in 3,059 of
/// 3,060 relayed jumps; s7-net-events section 6).
#[must_use]
pub fn jump_begin_relay(jumper: u64, jump: i64) -> Vec<RawMessage> {
    vec![
        wings_movement(jumper, false),
        action_event(
            jumper,
            net_event::BEGIN_JUMP_WITH_ID,
            &[Param::Int64(jump)],
            0,
        ),
    ]
}

/// `EndJumpWithId (i64 jump)`, no field 4, 39 B, relayed to the others (OBSERVED, a median of
/// 160 ms after the begin; s7-net-events section 6).
#[must_use]
pub fn jump_end_relay(jumper: u64, jump: i64) -> RawMessage {
    action_event(
        jumper,
        net_event::END_JUMP_WITH_ID,
        &[Param::Int64(jump)],
        0,
    )
}

/// `EnableWingsMovement {}` (39 B) or `DisableWingsMovement {}` (40 B), field 4 = 294, relayed to
/// the others under the player's id (OBSERVED, s7-net-events section 6).
#[must_use]
pub fn wings_movement(player: u64, enabled: bool) -> RawMessage {
    let name = if enabled {
        net_event::ENABLE_WINGS_MOVEMENT
    } else {
        net_event::DISABLE_WINGS_MOVEMENT
    };
    action_event(player, name, &[], net_event::WINGS_COMPONENT)
}

/// `LandedJumpWithId (i64 jump)`, no field 4, to the jumper and the others: the jump `jump`, not
/// ended, came down (OBSERVED 87: aw, na, cl; INFERRED when, [`net_event::LANDED_JUMP_WITH_ID`]).
#[must_use]
pub fn jump_landed(jumper: u64, jump: i64) -> RawMessage {
    action_event(
        jumper,
        net_event::LANDED_JUMP_WITH_ID,
        &[Param::Int64(jump)],
        0,
    )
}

/// `Deactivate {}` on the player's gliding 0x1EA, field 4 = 245, to the others: its glide ended
/// (OBSERVED 58, each at a glide's end: about 25 beside the jump's relay, the others beside a
/// landing, an interaction, or alone).
#[must_use]
pub fn glide_off(player: u64) -> RawMessage {
    action_event(
        player,
        net_event::DEACTIVATE,
        &[],
        net_event::GLIDING_COMPONENT_ID,
    )
}

/// `StartClientSpecial (string anim, bool) {4: 44}`: how the others see a player's special
/// animation, its `StartSpecial` as it was (FACT, the authority's sender; no capture).
#[must_use]
pub fn start_client_special(player: u64, anim: &[u8], on: bool) -> RawMessage {
    action_event(
        player,
        net_event::START_CLIENT_SPECIAL,
        &[
            Param::Text(libretrv_codec::Secret::new(anim.to_vec())),
            Param::Uint(u64::from(on)),
        ],
        net_event::EMOTE_COMPONENT_ID,
    )
}

/// `Correct (f64 client time, vec3f position, vec3f velocity) {4: 28}` on the own entity: the
/// authority puts its player back at `position` as of its `MovementUpdate` of `time` (OBSERVED aw
/// 2, a 35-byte blob; FACT the sender's first two).
#[must_use]
pub fn correct(own: u64, time: f64, position: [f32; 3], velocity: [f32; 3]) -> RawMessage {
    net_event_message(
        own,
        net_event::CORRECT,
        &[
            Param::F64(time),
            Param::Vec3f(position),
            Param::Vec3f(velocity),
        ],
        net_event::MOVEMENT_CONSTANT,
    )
}

/// `SetRotationLocal {0: player, 1: (quaternion), 4: 23}`: how the others see a player's facing
/// (OBSERVED form, a median of 0.25 s apart; s7-net-events section 5.3).
#[must_use]
pub fn rotation_local(player: u64, yaw: f32) -> RawMessage {
    action_event(
        player,
        net_event::SET_ROTATION_LOCAL,
        &[Param::Quat(yaw_quaternion(yaw))],
        net_event::TRANSFORM_COMPONENT_ID,
    )
}

/// The emotes the client plays, by `StartEmote`'s number (FACT, the name table `FUN_1405c0c50`;
/// 11 is `sleep` too): `(number, name)`, in number order.
pub const EMOTES: [(i64, &str); 10] = [
    (1, "sit"),
    (2, "stand"),
    (3, "wave"),
    (4, "sleep"),
    (5, "dance"),
    (6, "laugh"),
    (7, "shrug"),
    (8, "cry"),
    (9, "pose"),
    (10, "bow"),
];

/// `StartEmote {0: player, 1: (int emote), 4: 44}`: how the others see a player emote, the
/// animation [`EMOTES`] names (OBSERVED event on other players, s7-net-events section 14; the
/// handler and the numbers FACT, [`net_event::START_EMOTE`]).
#[must_use]
pub fn start_emote(player: u64, emote: i64) -> RawMessage {
    action_event(
        player,
        net_event::START_EMOTE,
        &[Param::Int(emote)],
        net_event::EMOTE_COMPONENT_ID,
    )
}

/// `TeleportTo {0: own, 1: (vec3f position, f32 0.0)}`, no field 4, 45 B, which the client
/// confirms with `FinishTeleport (vec3f position)` (OBSERVED: 2.115 and 2.128 s after an
/// `ability_homeworld` begin, to the hub's spawn; s7-net-events section 7.3).
#[must_use]
pub fn teleport_to(own: u64, position: [f32; 3]) -> RawMessage {
    action_event(
        own,
        net_event::TELEPORT_TO,
        &[Param::Vec3f(position), Param::F32(0.0)],
        0,
    )
}

/// Field 4 of the health component's events (`SetHealthLocal`, `DamageReceived`,
/// `OnDamageDealt`).
pub const HEALTH_COMPONENT_ID: u32 = 1;
/// Field 4 of `QueueCombatText`.
pub const COMBAT_TEXT_COMPONENT_ID: u32 = 308;
/// Field 4 of `PlayDyingEffects`.
const DYING_EFFECTS_COMPONENT_ID: u32 = 32;
/// Field 4 of `CancelFishing`.
pub const FISHING_COMPONENT_ID: u32 = 257;

/// `SetVelocity {0: entity, 1: (vec3f velocity), 4: 23}`: the entity moves at `velocity` from
/// where it is, until told otherwise; the client carries it along (OBSERVED form and dead
/// reckoning, s8-mob-motion sections 3.1 and 8).
#[must_use]
pub fn set_velocity(entity: u64, velocity: [f32; 3]) -> RawMessage {
    action_event(
        entity,
        net_event::SET_VELOCITY,
        &[Param::Vec3f(velocity)],
        net_event::TRANSFORM_COMPONENT_ID,
    )
}

/// `AddExternalVelocityLocal {0: entity, 1: (vec3f velocity), 4: 23}`: a knockback, which the
/// client adds to the entity's velocity (FACT `FUN_1408f8e60`; OBSERVED form, s8-mob-attacks
/// section 4.1).
#[must_use]
pub fn add_external_velocity(entity: u64, velocity: [f32; 3]) -> RawMessage {
    action_event(
        entity,
        net_event::ADD_EXTERNAL_VELOCITY_LOCAL,
        &[Param::Vec3f(velocity)],
        net_event::TRANSFORM_COMPONENT_ID,
    )
}

/// A mob sets off from `position` facing `yaw` at `velocity`, or stops there (a zero velocity), in
/// one frame: `SetRotationLocal`, `SetVelocity`, the locomotion state ([`mob_locomotion`]) and its
/// transform, at once where the official server spread them (OBSERVED, s8-mob-motion section 4.1).
#[must_use]
pub fn mob_motion(
    entity: u64,
    position: [f32; 3],
    yaw: f32,
    look: f32,
    velocity: [f32; 3],
) -> Vec<RawMessage> {
    vec![
        rotation_local(entity, yaw),
        set_velocity(entity, velocity),
        entity_update(
            entity,
            &[mob_motion_component(mob_locomotion(yaw, look, velocity))],
        ),
        mob_position(entity, position, velocity, yaw),
    ]
}

/// An ally sets off from `position` facing `yaw` at `velocity`, turns, changes its pace from `was`
/// to `pace` or stops there, in one frame: a mob's motion with the pace's change ([`ally_pace`])
/// after the net events (OBSERVED, docs/research/gear-items.md section 6.3).
#[must_use]
pub fn ally_motion(
    ally: u64,
    position: [f32; 3],
    yaw: f32,
    velocity: [f32; 3],
    was: libretrv_world::allies::Pace,
    pace: libretrv_world::allies::Pace,
    walk_slow: f32,
) -> Vec<RawMessage> {
    let mut frame = mob_motion(ally, position, yaw, yaw, velocity);
    frame.splice(2..2, ally_pace(ally, was, pace, walk_slow));
    frame
}

/// `UseItemInSlot {0: mob, 1: (uint slot)}`, no field 4: the mob uses the ability of its slot
/// `slot` (0, the basic attack), which shows its swing (OBSERVED, 16 in S1; s8-mob-attacks section
/// 2.1).
#[must_use]
pub fn mob_attack(mob: u64, slot: u64) -> RawMessage {
    action_event(mob, net_event::USE_ITEM_IN_SLOT, &[Param::Uint(slot)], 0)
}

/// `SetHealthLocal {0: entity, 1: (i64 health), 4: 1}`: the health after a hit, whole (OBSERVED on
/// mobs and players, s8-combat section 4.1, s8-mob-attacks section 4.1).
#[must_use]
pub fn set_health_local(entity: u64, health: i64) -> RawMessage {
    action_event(
        entity,
        net_event::SET_HEALTH_LOCAL,
        &[Param::Int64(health)],
        HEALTH_COMPONENT_ID,
    )
}

/// How a hit came, as `DamageReceived`'s two ints show it (OBSERVED: a melee hit on a mob
/// `(1, 0)`, a projectile's or a mob's hit `(0, 0)`; meanings UNKNOWN, s8-combat section 4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitKind {
    /// A player's melee swing.
    Melee,
    /// A projectile, or a mob's attack on a player.
    Other,
}

/// `DamageReceived {0: entity, 1: (int a, i64 attacker, i64 source, int b), 4: 1}`, with the
/// attacker as source (OBSERVED, s8-combat section 8.3, s8-mob-attacks section 4.1).
#[must_use]
pub fn damage_received(entity: u64, attacker: u64, kind: HitKind) -> RawMessage {
    let a = match kind {
        HitKind::Melee => 1,
        HitKind::Other => 0,
    };
    let attacker = i64::try_from(attacker).unwrap_or(0);
    action_event(
        entity,
        net_event::DAMAGE_RECEIVED,
        &[
            Param::Int(a),
            Param::Int64(attacker),
            Param::Int64(attacker),
            Param::Int(0),
        ],
        HEALTH_COMPONENT_ID,
    )
}

/// `PlayDyingEffects {0: mob, 1: (uint 2, vec3f facing, f32 1.0, f32 4.0), 4: 32}`, after the
/// killing blow's `DamageReceived`; the facing is the dying mob's forward vector (OBSERVED form,
/// 44 deaths; the meaning of 2, 1.0 and 4.0 UNKNOWN; s8-combat section 5).
#[must_use]
pub fn play_dying_effects(mob: u64, yaw: f32) -> RawMessage {
    action_event(
        mob,
        net_event::PLAY_DYING_EFFECTS,
        &[
            Param::Uint(2),
            Param::Vec3f([yaw.sin(), 0.0, yaw.cos()]),
            Param::F32(1.0),
            Param::F32(4.0),
        ],
        DYING_EFFECTS_COMPONENT_ID,
    )
}

/// The part loss component (FACT, the schema).
const PARTS_WIRE: u64 = 0x1B2;
/// The model rig (FACT, the schema).
const RIG_WIRE: u64 = 0x50;

/// Parts of `mob` came off: `parts` by their index in its 0x1B2 list of
/// `entries`: per part `DetachPart` as it comes off (FACT `FUN_1407046d0`, `FUN_140262000`), then
/// one update of the entries' f1 and 0x50 f1 (FACT `FUN_1407043a0`; OBSERVED on the shadow knight,
/// 75 of 75).
///
/// # Panics
///
/// Never: the components are the schema's.
#[must_use]
pub fn parts_lost(
    mob: u64,
    parts: &[(usize, libretrv_content::tables::PartEntry)],
    (entries, pieces): (usize, usize),
    now: bool,
) -> Vec<RawMessage> {
    const IN_SCHEMA: &str = "0x1B2 and 0x50 are the schema's";
    let detach = |(_, part): &(usize, libretrv_content::tables::PartEntry)| {
        let sides = [&part.attach, &part.sound].map(|text| Param::text(text.as_bytes()));
        action_event(
            mob,
            net_event::DETACH_PART,
            &sides,
            net_event::PARTS_COMPONENT,
        )
    };
    let mut frame: Vec<RawMessage> = parts.iter().filter(|_| now).map(detach).collect();
    let mut list = Delta::new(PARTS_WIRE).expect(IN_SCHEMA);
    let mut rig = Delta::new(RIG_WIRE).expect(IN_SCHEMA);
    for (index, piece) in parts
        .iter()
        .filter_map(|(i, part)| Some((*i, part.piece.as_ref()?)))
    {
        let lost = Val::Obj(Obj::new().with(1, Val::Str(piece.model.clone())));
        list.set_index(0, entries as u64, index as u64, lost)
            .expect(IN_SCHEMA);
        rig.remove_entry(1, piece.key).expect(IN_SCHEMA);
    }
    rig.map_count(1, pieces as u64).expect(IN_SCHEMA);
    let mut run = UpdateBuilder::new();
    frame.push(entity_update(
        mob,
        &[run.push_delta(&list).push_delta(&rig).bytes()],
    ));
    frame
}

/// `PlayDyingEffects {0: player, 1: (uint 2, vec3f away, f32 1.0, f32 4.0), 4: 32}` of a dying
/// player: `away` the unit vector from its killer to it on the ground plane (the PS4 stub's;
/// OBSERVED PC 0 for a death in lava), and 4.0 (OBSERVED PC: the club world's death 1 of 1, the
/// minigame's 2 of 2 and the Pinnacle's 2 of 2; the PS4 stub's 2.0 not seen on PC).
#[must_use]
pub fn player_dying_effects(player: u64, away: [f32; 3]) -> RawMessage {
    let last = 4.0;
    action_event(
        player,
        net_event::PLAY_DYING_EFFECTS,
        &[
            Param::Uint(2),
            Param::Vec3f(away),
            Param::F32(1.0),
            Param::F32(last),
        ],
        DYING_EFFECTS_COMPONENT_ID,
    )
}

/// `OnFloorSetCompleted {0: own, 1: (int floor − 1, int difficulty, f32 seconds, list[int]), 4:
/// 313}`: the player's run cleared floor `floor` (from 1) at `difficulty` in the run's `seconds`,
/// with the floor's list (OBSERVED 103-463 capture, 6 of 6; the list's meaning
/// UNKNOWN). The client's 0x272 handler shows the boss's defeat (INFERRED, the protocol map).
#[must_use]
pub fn floor_set_completed(
    own: u64,
    floor: usize,
    difficulty: i64,
    seconds: f32,
    list: &[i64],
) -> RawMessage {
    let floor = i64::try_from(floor.saturating_sub(1)).unwrap_or_default();
    let list = list.iter().map(|&item| Param::Int(item)).collect();
    action_event(
        own,
        net_event::ON_FLOOR_SET_COMPLETED,
        &[
            Param::Int(floor),
            Param::Int(difficulty),
            Param::F32(seconds),
            Param::List(list),
        ],
        net_event::FLOOR_SET_COMPLETED_COMPONENT,
    )
}

/// `GrantExperience {0: own, 1: (int amount), 4: 10}`: experience the player's active class gained,
/// to its own client, which shows "+n XP" (OBSERVED form in S1's kill frames, 36 B; FACT what the
/// client does, `FUN_14021bf00`).
#[must_use]
pub fn grant_experience(own: u64, amount: u32) -> RawMessage {
    action_event(
        own,
        net_event::GRANT_EXPERIENCE,
        &[Param::Int(i64::from(amount))],
        net_event::CLASS_PROGRESS_COMPONENT,
    )
}

/// `ApplyEffects {0: own, 1: (string particles, string sound, string text), 4: 399}`: the player
/// found loot whose roll tells it so, to its own client, which plays the particles and the sound
/// and shows the text (OBSERVED: c1's and hub-world's Chaos Chest drops, in the frame of the
/// chest's death after its cubes; FACT the handler, `FUN_140145540`).
#[must_use]
pub fn apply_effects(own: u64, found: &Found) -> RawMessage {
    let Found {
        particles,
        sound,
        text,
    } = found;
    action_event(
        own,
        net_event::APPLY_EFFECTS,
        &[
            Param::text(particles.as_str()),
            Param::text(sound.as_str()),
            Param::text(text.as_str()),
        ],
        net_event::APPLY_EFFECTS_COMPONENT_ID,
    )
}

/// `ApplyLevelUpEffects {0: player, 1: (int level, uint 0), 4: 10}`: the player's class reached
/// `level`, not by prestige; every client that sees the player plays the level-up particles (FACT,
/// `FUN_14021b220`; the form OBSERVED on other players in S1).
#[must_use]
pub fn apply_level_up_effects(player: u64, level: u32) -> RawMessage {
    action_event(
        player,
        net_event::APPLY_LEVEL_UP_EFFECTS,
        &[Param::Int(i64::from(level)), Param::Uint(0)],
        net_event::CLASS_PROGRESS_COMPONENT,
    )
}

/// The source of an admin's mastery grant (ours): none the client names, so that it shows the
/// mastery gain without a source's message (FACT: the client's handler `FUN_14025efa0` shows one
/// for the sources 0 to 5, 7 to 19, 21, 22 and 29, nothing for any other).
pub const MASTERY_NO_SOURCE: i64 = -1;

/// `GrantExperience {0: own, 1: (int points, int source, int detail, string name), 4: 226}`:
/// TRV mastery experience the player gained, to its own client (OBSERVED form, the goldens'
/// mastery grants; FACT the client's reading, `FUN_14013e2d0`).
#[must_use]
pub fn mastery_experience(
    own: u64,
    points: u32,
    source: i64,
    (detail, name): (i64, &str),
) -> RawMessage {
    let index = net_event::MASTERY_COMPONENT;
    track_grant(own, index, points, source, (detail, name))
}

/// [`mastery_experience`] of `track`: on the Geode mastery's 432 for its track (OBSERVED form,
/// na: 11 grants, each of 0 points beside a class level's TRV grant). `None` for Battle Level,
/// whose component (0x2C2, index 353) the client builds from no class of its own to take a net
/// event (FACT: its only factory is the shared one, `FUN_1408e5fb0`).
#[must_use]
pub fn track_experience(
    own: u64,
    track: Track,
    points: u32,
    source: i64,
    (detail, name): (i64, &str),
) -> Option<RawMessage> {
    let index = track_index(track)?;
    Some(track_grant(own, index, points, source, (detail, name)))
}

/// `GrantExperience` on the component of registry index `index`.
fn track_grant(
    own: u64,
    index: u32,
    points: u32,
    source: i64,
    (detail, name): (i64, &str),
) -> RawMessage {
    let params = [
        Param::Int(i64::from(points)),
        Param::Int(source),
        Param::Int(detail),
        Param::Text(libretrv_codec::Secret::new(name.as_bytes().to_vec())),
    ];
    action_event(own, net_event::GRANT_EXPERIENCE, &params, index)
}

/// The registry index of `track`'s component, field 4 of its grants and level ups; `None` for
/// Battle Level's, which takes none ([`track_experience`]).
fn track_index(track: Track) -> Option<u32> {
    match track {
        Track::Trv => Some(net_event::MASTERY_COMPONENT),
        Track::Geode => Some(net_event::GEODE_MASTERY_COMPONENT),
        Track::Pvp => None,
    }
}

/// `OnCompletedBadge {0: own, 1: (string group, int rank), 4: 297}`: the player earned `group`'s
/// tier of `rank` (`net_event::ON_COMPLETED_BADGE`).
#[must_use]
pub fn completed_badge(own: u64, group: &str, rank: i64) -> RawMessage {
    let group = Param::Text(libretrv_codec::Secret::new(group.as_bytes().to_vec()));
    let params = [group, Param::Int(rank)];
    let component = net_event::BADGES_COMPONENT_ID;
    action_event(own, net_event::ON_COMPLETED_BADGE, &params, component)
}

/// `ApplyLevelUpEffects {0: player, 1: (int level, uint 0), 4: 226}`: the player's TRV mastery
/// reached `level`; every client that sees the player plays the mastery's level-up (OBSERVED form
/// on other players in the goldens; FACT the client's handler, `FUN_14025f9a0`). The Geode track's
/// goes on 432 (INFERRED from the shared class; the exe holds `$GeodeMasteryRankUp`); Battle
/// Level's on none ([`track_experience`]).
#[must_use]
pub fn track_level_up(player: u64, track: Track, level: u32) -> Option<RawMessage> {
    Some(action_event(
        player,
        net_event::APPLY_LEVEL_UP_EFFECTS,
        &[Param::Int(i64::from(level)), Param::Uint(0)],
        track_index(track)?,
    ))
}

/// `OnDeathSave {0: own, 1: (), 4: 1}`: a lethal hit left the player at 1, to its own client
/// (OBSERVED 7 of 7 with survival, 0 with a real death; the PS4 stub's lead does not hold on PC).
#[must_use]
pub fn on_death_save(own: u64) -> RawMessage {
    action_event(own, net_event::ON_DEATH_SAVE, &[], HEALTH_COMPONENT_ID)
}

/// `OnPlayerDeath {0: player, 1: ()}`, no field 4: the player died; its own client turns the
/// respawn keys on (FACT, `FUN_140491270`).
#[must_use]
pub fn on_player_death(player: u64) -> RawMessage {
    action_event(player, net_event::ON_PLAYER_DEATH, &[], 0)
}

/// `OnPlayerResurrect {0: player, 1: ()}`, no field 4: the dead player lives again (FACT,
/// `FUN_1404912e0`).
#[must_use]
pub fn on_player_resurrect(player: u64) -> RawMessage {
    action_event(player, net_event::ON_PLAYER_RESURRECT, &[], 0)
}

/// What a number over a target shows, `QueueCombatText`'s int (OBSERVED, s8-combat sections 4.1
/// and 4.2; the chloromancer golden).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CombatText {
    /// A hit's kind, its `DamageParameters` f22 (INFERRED; OBSERVED it fits every kind seen: 1 a
    /// bullet's, 2 an explosion's, 0 a cyclone's, 4 a minion's and a plant's).
    Hit(i64),
    /// 3, on about a fifth of the hits: a critical hit (INFERRED).
    Critical,
    /// 5: a heal (72 of 72).
    Heal,
}

impl CombatText {
    /// A hit's of the kind `kind`, critical or not.
    #[must_use]
    pub fn hit(kind: i64, critical: bool) -> Self {
        if critical {
            Self::Critical
        } else {
            Self::Hit(kind)
        }
    }

    fn wire(self) -> i64 {
        match self {
            Self::Hit(kind) => kind,
            Self::Critical => 3,
            Self::Heal => 5,
        }
    }
}

/// `QueueCombatText {0: attacker, 1: (i64 attacker, i64 target, i64 amount, int kind), 4: 308}`,
/// to the attacker only: the number over the target, of `kind`.
#[must_use]
pub fn queue_combat_text(attacker: u64, target: u64, amount: i64, kind: CombatText) -> RawMessage {
    let signed = |id: u64| i64::try_from(id).unwrap_or(0);
    action_event(
        attacker,
        net_event::QUEUE_COMBAT_TEXT,
        &[
            Param::Int64(signed(attacker)),
            Param::Int64(signed(target)),
            Param::Int64(amount),
            Param::Int(kind.wire()),
        ],
        COMBAT_TEXT_COMPONENT_ID,
    )
}

/// `OnDamageDealt {0: dealer, 1: (i64 target, i64 amount), 4: 1}`, to the dealer's player only: a
/// player that hit a mob, or a mob's hit to the player it hit (OBSERVED, s8-combat section 4.1,
/// s8-mob-attacks section 4.1).
#[must_use]
pub fn on_damage_dealt(dealer: u64, target: u64, amount: i64) -> RawMessage {
    action_event(
        dealer,
        net_event::ON_DAMAGE_DEALT,
        &[
            Param::Int64(i64::try_from(target).unwrap_or(0)),
            Param::Int64(amount),
        ],
        HEALTH_COMPONENT_ID,
    )
}

/// `SpawnedLure {0: player, 1: (int64 bobber), 4: 257}`: the fisher's bobber floats (FACT the
/// handler `FUN_1406d4640`, which takes it in state 1 alone; OBSERVED on an observer, in the
/// bobber's frame; ours to the owner).
#[must_use]
pub fn spawned_lure(player: u64, bobber: u64) -> RawMessage {
    // The id's eight bytes as they are.
    let bobber = Param::Int64(bobber as i64);
    action_event(
        player,
        net_event::SPAWNED_LURE,
        &[bobber],
        FISHING_COMPONENT_ID,
    )
}

/// `SpawnedLoot {0: player, 1: (int rarity), 4: 257}`, to the fisher alone after its catch's drop:
/// its client plays `Play_fishing_catch_<KItemRarity>` (FACT `FUN_1406d43e0`, which does nothing
/// else; ours the frame).
#[must_use]
pub fn spawned_loot(player: u64, rarity: i64) -> RawMessage {
    action_event(
        player,
        net_event::SPAWNED_LOOT,
        &[Param::Int(rarity)],
        FISHING_COMPONENT_ID,
    )
}

/// `CancelFishing {0: player, 1: (), 4: 257}`, with every hit on a player, fishing or not
/// (OBSERVED, 46 of 46; s8-mob-attacks section 4.1).
#[must_use]
pub fn cancel_fishing(player: u64) -> RawMessage {
    action_event(player, net_event::CANCEL_FISHING, &[], FISHING_COMPONENT_ID)
}

/// The fishing service `service`'s nibble chance `chance`: `WORLD_ENTITY_UPDATE {0: service, 1:
/// its whole 0x7F4, f0 the chance}` (OBSERVED aw, na: `f40f 06 04 <f32> 1e`).
#[must_use]
pub fn fishing_nibble(service: u64, chance: f32) -> RawMessage {
    let mut body =
        libretrv_entity::Body::new(crate::world::content::FISHING_SERVICE).expect("in the schema");
    body.set(0, Val::F32(chance)).expect("its field 0");
    let mut update = UpdateBuilder::new();
    update.push(&body);
    super::entities::entity_update(service, &[update.bytes()])
}

/// `WORLD_AREA_TAG {0: "FishingPoolGroup"}`, to the others at a cast's end (OBSERVED S1, 9 in the
/// hub).
#[must_use]
pub fn fishing_area_tag() -> RawMessage {
    wire::WorldAreaTag {
        tag: "FishingPoolGroup".to_owned(),
        ..wire::WorldAreaTag::default()
    }
    .to_raw()
}

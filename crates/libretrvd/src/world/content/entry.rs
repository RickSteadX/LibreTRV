//! The hub entry trvd serves every player entering a world ([`HubEntry`]): the parts of an entry
//! the official server sent, held as a world model, and the players trvd builds into it.
//!
//! `trvcap world-entry --without-own-entity` cuts an entry out of a redacted capture into a
//! `trv-world-entry/2` file, which [`CapturedEntryContent`] reads. [`HubEntry::new`] holds its
//! parts as the typed structs of the schema set trvd speaks ([`wire`]):
//!
//! | Part | Message | What trvd puts in |
//! |---|---|---|
//! | the descriptor | `WORLD_DATA`: the world id and the world object | the world id, in field 0 and as eight bytes inside the world object |
//! | the services ([`ServiceEntity`]) | `WORLD_SERVICE_STATE`: an entity id, the service's entity, its name | entity ids, in field 0 and in the entity's header |
//! | the notices | `WORLD_LOCALIZED_NOTICE`: a locale, a key, a text | nothing |
//! | the permission state | `WORLD_PERMISSION_STATE` | the player's Glyph account id, in field 0; [`PERMISSIONS_OPEN`] in fields 1 to 3 |
//! | the spawn burst | `WORLD_SPAWN_ENTITY`: an entity id, its entity, its cell, its owner | entity ids, in fields 0 and 6 and in the entity's header |
//! | the own line | `WORLD_LOCAL_PLAYER_LOADED` | the player's entity id, in field 0, and its own entity, in field 2 |
//!
//! A typed part writes an integer by the value rule, as the official encoders do (OBSERVED: 0 and
//! 1 on wires 0 and 1, larger values on wire 3, negative ones on wire 2), where a message kept as
//! captured keeps the wire its field had. A part is held typed only when it encodes back to its
//! captured bytes, so the two differ only where trvd puts 0 or 1 in place of a larger id; trvd
//! hands its players ids above every id the file names ([`HubEntry::highest_entity_id`]), so that
//! does not happen with a real entry (INFERRED).
//!
//! # An adventure world's entry
//!
//! An adventure world of a tier gets an entry made from the hub's ([`HubEntry::adventure`]): what
//! every world's entry holds stays, the hub's own world goes.
//! OBSERVED in the adventure capture, whose three adventure entries hold the hub entry's kinds
//! of message less its entities:
//!
//! | Part | The adventure world's entry |
//! |---|---|
//! | `WORLD_DATA` | trvd's own, the world's definition ([`crate::protocol::WorldDefinition::adventure`]) |
//! | `WORLD_ZONE_STATE` | the hub's, empty (the official adventure worlds' hold column states, UNKNOWN) |
//! | the map data | the column manifest of the entry's columns and a stub of each, which the world's model fills |
//! | the notices, the permission state | the hub's |
//! | the own `SetEffectivePrivilegeLevel` | the hub's (OBSERVED: 100 in the hub and in all three adventure worlds), or the player's privilege when an admin set one (`PlayerProfile::privilege`) |
//! | the services | the hub's less [`HUB_ONLY_SERVICES`] (OBSERVED: 26 of the hub's 28), the fishing service's nibble chance 0 ([`FISHING_SERVICE`], OBSERVED) |
//! | the own line | the hub's, with the player built into it |
//! | the hub's spawn burst, its entity updates and events, its map columns and block changes | left out |
//!
//! Nothing of the file is logged by value: [`HubEntrySummary`] and `Debug` describe the entry by
//! counts.

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::sync::Arc;

use bytes::Bytes;
use libretrv_codec::typed::Message;
use libretrv_codec::{Blob, RawMessage};
use libretrv_content::tables::ItemCatalog;
use libretrv_content::tables::{INTERACTION_REQUIREMENT_COMPONENT, VISIBILITY_FLAG_COMPONENT};
use libretrv_entity::{Body, ComponentView, Delta, EntityView, UpdateView, Val, wires};
use libretrv_world::inventory::ContainerKind;
use libretrv_world::item_limits::ItemLimits;
use libretrv_world::new_start::NewStart;
use libretrv_world::{ItemStack, PlotSpec};
use tracing::{error, warn};

use super::captured::{
    Captured, CapturedEntryContent, Ids, MAP_DATA, OWN_ENTITY_FIELD, PLAYER_LOADED, Subst,
    WORLD_DATA, encode_base64,
};
use super::{
    Changes, EntryContext, Equippable, MasteryShown, OwnIds, PlayerBuilder, PlayerProfile, wire,
};

/// The hub's services an adventure world's entry leaves out (OBSERVED: S1's adventure world and
/// the three of the adventure capture held every service of the hub but these,
/// docs/research/s2b-s7a-login-anatomy.md section 4.2).
pub const HUB_ONLY_SERVICES: [&str; 2] = ["invasion", "progression"];

/// The world service that holds the respawn rule (OBSERVED: `respawn_controller` in the hub and
/// the Sky Realm).
const RESPAWN_SERVICE: &str = "respawn_controller";

/// The respawn rule's component, the "wave respawn rule" (index 199; FACT, the schema): f0 an
/// enum, f3 a position (OBSERVED: the hub's 2 and its spawn, the Sky Realm's 0 and the origin).
const RESPAWN_RULE: u64 = 0x18E;

/// The end of the hub's respawn service's path, its 0x0 f0 (OBSERVED:
/// `/kiwi/bin/server_data/scenario/services/respawn_hub`).
const HUB_RESPAWN: &str = "/respawn_hub";

/// The fishing service's component, `FishingService` (index 1018; FACT, the schema): field 0 the
/// chance a lure nibbles before its bite (FACT `FUN_1406d6f70`).
pub(crate) const FISHING_SERVICE: u64 = 0x7F4;

/// An adventure world's [`FISHING_SERVICE`] body: no nibble, f0 0.0 (OBSERVED in every adventure
/// world of the goldens; the hubs' are 0.018 to 0.94, which the hub's entry keeps).
fn adventure_fishing_body() -> Vec<u8> {
    let mut body = libretrv_entity::Body::new(FISHING_SERVICE).expect("in the schema");
    body.set(0, Val::F32(0.0)).expect("its field 0");
    body.encode()
}

/// The net events about the player's own entity that an adventure world's entry keeps from the
/// hub's: its privilege level (OBSERVED: 100 in the hub and in the three adventure worlds of the
/// adventure capture).
const OWN_EVENTS: [&str; 1] = ["SetEffectivePrivilegeLevel"];

/// [`super::START_LEVEL`] as the builder's levels count.
const START_LEVEL_U64: u64 = super::START_LEVEL.unsigned_abs();

/// The codec name of `WORLD_LOCAL_PLAYER_LOADED` field 2 in the schema set.
const OWN_ENTITY_CODEC: &str = "ReflectionBody";

/// The entity id the made-up capture of [`HubEntry::synthetic`] gave its player.
const SYNTHETIC_OWN: u64 = 4_242;
/// The world id the made-up capture of [`HubEntry::synthetic`] entered.
const SYNTHETIC_WORLD: i64 = -81_000;

/// Why an entry file and the builder do not make a hub entry.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HubEntryError {
    /// The entry file carries the captured own entity (`trv-world-entry/1`).
    #[error(
        "the entry file is a trv-world-entry/1 file, which carries its owner's whole profile; \
         trvd builds its players into the trv-world-entry/2 file, which has none (trvcap \
         world-entry --without-own-entity)"
    )]
    NotShared,
    /// The starter class is not one the builder has.
    #[error("the starter class {0} is not one of the builder's classes")]
    UnknownStarter(i64),
    /// The own `WORLD_LOCAL_PLAYER_LOADED` does not read as its struct, does not encode back to
    /// its captured bytes, or holds what trvd cannot keep beside the own entity it builds.
    #[error(
        "the entry's own WORLD_LOCAL_PLAYER_LOADED does not read as {}'s, or carries a \
         substitution or a field trvd cannot keep where it builds the own entity; write the \
         file again with trvcap world-entry --without-own-entity",
        wire::SCHEMA_SET
    )]
    OwnLine,
}

/// `message` with `privilege` in place of its level, when it is the `SetEffectivePrivilegeLevel
/// (int)` about `own` (the entry's, as captured: the hub's 100, OBSERVED); `None` otherwise.
fn privilege_level(message: &RawMessage, own: u64, privilege: i64) -> Option<RawMessage> {
    let mut event = wire::WorldNetEvent::from_raw(message).ok()?;
    if event.entity_id != own || event.event_name != OWN_EVENTS[0] {
        return None;
    }
    event.params = libretrv_codec::Blob::new(
        "NetEventParams",
        crate::world::net_event::encode_params(&[crate::world::net_event::Param::Int(privilege)]),
    );
    let mut raw = event.to_raw();
    // The entity id as a wire-3 varint, as the entry's events carry it.
    for field in &mut raw.fields {
        if field.num == 0 {
            *field = libretrv_codec::RawField::new(0, libretrv_codec::RawValue::Varint(own));
        }
    }
    Some(raw)
}

/// A world service of the entry: one `WORLD_SERVICE_STATE`. The services are game-generic (27 of
/// 28 bodies were byte-identical in both S1 hub logins, OBSERVED). `Debug` leaves the name and the
/// entity out.
#[derive(Clone, PartialEq, Eq)]
pub struct ServiceEntity {
    /// Its entity id (field 0): a small id, 1 to 42 in S1 (OBSERVED).
    pub id: u64,
    /// The service's name (field 2), such as `portalservice`; absent on 3 of S1's 82 (OBSERVED).
    pub name: Option<String>,
    /// Its entity (field 1), `[kind][zigzag id][...]`: kind 0x36, or 0x22 on three unnamed
    /// 10-byte ones (OBSERVED).
    pub entity: Bytes,
}

impl ServiceEntity {
    /// The service as `WORLD_SERVICE_STATE` carries it.
    #[must_use]
    pub fn message(&self) -> wire::WorldServiceState {
        wire::WorldServiceState {
            entity_id: Some(self.id),
            entity: self.entity.clone(),
            service_name: self.name.clone(),
            unknown_fields: Vec::new(),
        }
    }

    /// The service `message` holds: `None` without an entity id, or with a field the struct does
    /// not name.
    fn from_message(message: wire::WorldServiceState) -> Option<Self> {
        if !message.unknown_fields.is_empty() {
            return None;
        }
        Some(Self {
            id: message.entity_id?,
            name: message.service_name,
            entity: message.entity,
        })
    }
}

impl fmt::Debug for ServiceEntity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServiceEntity")
            .field("id", &self.id)
            .field("named", &self.name.is_some())
            .field("entity_bytes", &self.entity.len())
            .finish()
    }
}

/// How a typed part of the entry reads from a captured message and takes the file's
/// substitutions (module docs).
trait Fill: Clone {
    /// The part `message` holds, if it decodes as one.
    fn decode(message: &RawMessage) -> Option<Self>;
    /// The part as a message.
    fn encode(&self) -> RawMessage;
    /// Whether the part has a field for `subst`.
    fn takes(subst: Subst) -> bool;
    /// Fills in `subst`, one [`Fill::takes`] took, for the entry `ids` describes.
    fn fill(&mut self, ids: &Ids, subst: Subst);
}

impl Fill for wire::WorldData {
    fn decode(message: &RawMessage) -> Option<Self> {
        Self::from_raw(message).ok()
    }

    fn encode(&self) -> RawMessage {
        self.to_raw()
    }

    fn takes(subst: Subst) -> bool {
        matches!(
            subst,
            Subst::World(0) | Subst::WorldFixed64(1, _) | Subst::EntityFixed64(1, _)
        )
    }

    fn fill(&mut self, ids: &Ids, subst: Subst) {
        match subst {
            Subst::World(_) => self.world_id = Some(ids.world()),
            Subst::WorldFixed64(_, at) => self.world = ids.world_fixed64(&self.world, at),
            Subst::EntityFixed64(_, at) => self.world = ids.entity_fixed64(&self.world, at),
            _ => {}
        }
    }
}

impl Fill for ServiceEntity {
    fn decode(message: &RawMessage) -> Option<Self> {
        wire::WorldServiceState::from_raw(message)
            .ok()
            .and_then(Self::from_message)
    }

    fn encode(&self) -> RawMessage {
        self.message().to_raw()
    }

    fn takes(subst: Subst) -> bool {
        matches!(
            subst,
            Subst::Entity(0)
                | Subst::EntityHeader(1)
                | Subst::EntityFixed64(1, _)
                | Subst::WorldFixed64(1, _)
        )
    }

    fn fill(&mut self, ids: &Ids, subst: Subst) {
        match subst {
            Subst::Entity(_) => self.id = ids.entity(self.id),
            Subst::EntityHeader(_) => self.entity = ids.header(&self.entity),
            Subst::EntityFixed64(_, at) => self.entity = ids.entity_fixed64(&self.entity, at),
            Subst::WorldFixed64(_, at) => self.entity = ids.world_fixed64(&self.entity, at),
            _ => {}
        }
    }
}

impl Fill for wire::WorldLocalizedNotice {
    fn decode(message: &RawMessage) -> Option<Self> {
        Self::from_raw(message).ok()
    }

    fn encode(&self) -> RawMessage {
        self.to_raw()
    }

    fn takes(_: Subst) -> bool {
        false
    }

    fn fill(&mut self, _: &Ids, _: Subst) {}
}

/// What `WORLD_PERMISSION_STATE` f1 to f3 hold for every player at every entry, whichever cut the
/// entry came from: 3, which opens each gate. FACT, the 457 exe: the handler `FUN_1404ec930` keeps
/// f1 to f3 XOR f0, and the client tests each back against its player's +0x530, `FUN_140935760`
/// passing 1 and 3 and `FUN_1409357b0` 2 and 3. f1 gates the Marketplace: its window
/// (`FUN_1402e3fa0`, either test), the buy (`FUN_1402e7c90`, the first) and the sale
/// (`FUN_1402e91b0`, the second); f2 trading: the post (`FUN_1402a04a0`) and the trade window
/// (`FUN_140393b90`), either test; f3 the club chest's window (`FUN_14026c0c0`), either test.
/// OBSERVED: 3, 3, 3 at 16 of 16 aw entries (an established account); none of f1 to f3 at 10 of
/// 10 na entries (a fresh account), so each gate read 0 and showed "a purchase worth 5 USD" (rig,
/// the November hub). Ours: no purchase of trvd's lifts them, so every player gets the
/// established account's values; what may trade stays each item's 0x62 f14 (data/trading.yaml).
pub const PERMISSIONS_OPEN: u32 = 3;

/// `permission` with f1 to f3 at [`PERMISSIONS_OPEN`] and f0 always the player's account: the
/// client XORs each gate with f0 and tests it against its player's +0x530 (FACT, above), so a cut
/// that left f0 unmarked (the November hub's, OBSERVED: a pseudonym and no substitution) shut every
/// gate whatever f1 to f3 held.
fn opened(mut permission: Part<wire::WorldPermissionState>) -> Part<wire::WorldPermissionState> {
    let open = Some(PERMISSIONS_OPEN);
    let part = &mut permission.part;
    (part.unknown_1, part.unknown_2, part.unknown_3) = (open, open, open);
    if !permission.subst.contains(&Subst::Account(0)) {
        permission.subst.push(Subst::Account(0));
    }
    permission
}

impl Fill for wire::WorldPermissionState {
    fn decode(message: &RawMessage) -> Option<Self> {
        Self::from_raw(message).ok()
    }

    fn encode(&self) -> RawMessage {
        self.to_raw()
    }

    fn takes(subst: Subst) -> bool {
        matches!(subst, Subst::Account(0))
    }

    fn fill(&mut self, ids: &Ids, subst: Subst) {
        if let Subst::Account(_) = subst {
            self.account_id = Some(ids.account());
        }
    }
}

impl Fill for wire::WorldSpawnEntity {
    fn decode(message: &RawMessage) -> Option<Self> {
        Self::from_raw(message).ok()
    }

    fn encode(&self) -> RawMessage {
        self.to_raw()
    }

    fn takes(subst: Subst) -> bool {
        matches!(
            subst,
            Subst::Entity(0 | 6)
                | Subst::EntityHeader(1)
                | Subst::EntityFixed64(1, _)
                | Subst::WorldFixed64(1, _)
        )
    }

    fn fill(&mut self, ids: &Ids, subst: Subst) {
        match subst {
            Subst::Entity(0) => self.entity_id = self.entity_id.map(|id| ids.entity(id)),
            Subst::Entity(_) => {
                self.owner_entity_id = self.owner_entity_id.map(|id| ids.entity(id));
            }
            Subst::EntityHeader(_) => self.entity = ids.header(&self.entity),
            Subst::EntityFixed64(_, at) => self.entity = ids.entity_fixed64(&self.entity, at),
            Subst::WorldFixed64(_, at) => self.entity = ids.world_fixed64(&self.entity, at),
            _ => {}
        }
    }
}

impl Fill for wire::WorldLocalPlayerLoaded {
    fn decode(message: &RawMessage) -> Option<Self> {
        Self::from_raw(message).ok()
    }

    fn encode(&self) -> RawMessage {
        self.to_raw()
    }

    fn takes(subst: Subst) -> bool {
        matches!(subst, Subst::Entity(0))
    }

    fn fill(&mut self, ids: &Ids, subst: Subst) {
        if let Subst::Entity(_) = subst {
            self.entity_id = ids.entity(self.entity_id);
        }
    }
}

/// A typed part of the entry and the substitutions the file names on it.
#[derive(Clone)]
struct Part<T> {
    part: T,
    subst: Vec<Subst>,
}

impl<T: Fill> Part<T> {
    /// `captured` as a typed part: `None` when it does not decode as one, the part does not
    /// encode back to the captured bytes, or the part has no field for one of its substitutions.
    fn read(captured: &Captured) -> Option<Self> {
        if !captured.subst.iter().all(|subst| T::takes(*subst)) {
            return None;
        }
        let part = T::decode(&captured.message)?;
        let same = part.encode().encode().ok()? == captured.message.encode().ok()?;
        same.then(|| Self {
            part,
            subst: captured.subst.clone(),
        })
    }

    /// The part for the entry `ids` describes, its values filled in in the order a captured
    /// message gets them.
    fn filled(&self, ids: &Ids) -> T {
        let mut part = self.part.clone();
        for subst in super::captured::fill_order(&self.subst) {
            part.fill(ids, subst);
        }
        part
    }
}

/// `service` with trvd's atlas ([`super::atlas_body`]) in place of the `AtlasPortalService` its
/// entity holds ([`with_component`]); `None` when it holds no atlas or cannot take trvd's.
fn with_trvds_atlas(service: &Part<ServiceEntity>) -> Option<Part<ServiceEntity>> {
    with_component(service, super::ATLAS_SERVICE, &super::atlas_body())
}

/// The first of `services` that holds a Daily Bonus 0x228, by index, with it on each weekday,
/// Monday 0, then on each in a Bonus Week, 7 on ([`crate::protocol::daily_bonus_body`]); `None`
/// when none holds one or one cannot be built (logged once).
fn daily_bonus_days(services: &[Part<ServiceEntity>]) -> Option<(usize, Vec<Part<ServiceEntity>>)> {
    let wire = crate::protocol::DAILY_BONUS_SERVICE;
    services.iter().enumerate().find_map(|(at, service)| {
        let view = EntityView::parse(&service.part.entity).ok()?;
        let captured = view.component(wire)?;
        let days = (0..14).map(|day| {
            let body = crate::protocol::daily_bonus_body(captured, day % 7, day >= 7);
            let body = body
                .inspect_err(
                    |error| warn!(%error, "the entry's Daily Bonus keeps its captured day"),
                )
                .ok()?;
            with_component(service, wire, &body)
        });
        Some((at, days.collect::<Option<Vec<_>>>()?))
    })
}

/// The contests' component, which the entry's leaderboard service carries ([`service_taking`]).
const CONTESTS: u64 = crate::protocol::CONTESTS_COMPONENT;

/// The hourly challenge's component, which the entry's `challengeservice` carries.
const CHALLENGE: u64 = crate::protocol::challenges::CHALLENGE_SERVICE_COMPONENT;

/// The world permissions' component, which the entry's `worldpermissions` service carries (a club's
/// world's zone records, `crate::protocol::clubs::world_permissions_body`).
const PERMISSIONS: u64 = crate::protocol::clubs::WORLD_PERMISSIONS;
/// The live events' component, which the entry's `scheduledeventservice` carries
/// ([`super::EventSchedule`]).
const SCHEDULE: u64 = super::SCHEDULE_COMPONENT;
/// The `ItemRestrictionService`'s `ItemRestrictionData` (FACT, component 0x3C2, index 481).
const ITEM_RESTRICTIONS: u64 = 0x3C2;

/// The index in `services` of the first that holds the component `wire` (the contests' 0x2E6, the
/// hourly challenge's 0x24E, the world permissions' 0xE4, the live events' 0x2FA), when it takes
/// trvd's ([`with_component`], logged once); `None` when none holds one or it cannot.
fn service_taking(services: &[Part<ServiceEntity>], wire: u64) -> Option<usize> {
    let holds = |service: &Part<ServiceEntity>| {
        let view = EntityView::parse(&service.part.entity).ok();
        view.is_some_and(|view| view.component(wire).is_some())
    };
    let at = services.iter().position(holds)?;
    // What it refuses is the entity, whatever the body.
    with_component(&services[at], wire, &[]).map(|_| at)
}

/// `service` with `body` in place of the component `wire` its entity holds, every other
/// component and the entity's header as captured; `None` when it holds no such component.
fn with_component(
    service: &Part<ServiceEntity>,
    wire: u64,
    body: &[u8],
) -> Option<Part<ServiceEntity>> {
    with_component_as(service, wire, wire, body)
}

/// [`with_component`] with the component `into`, of `body`, in the place of `wire`'s.
fn with_component_as(
    service: &Part<ServiceEntity>,
    wire: u64,
    into: u64,
    body: &[u8],
) -> Option<Part<ServiceEntity>> {
    let entity = &service.part.entity;
    let view = libretrv_entity::EntityView::parse(entity).ok()?;
    view.component(wire)?;
    let at_offset = service
        .subst
        .iter()
        .any(|subst| matches!(subst, Subst::EntityFixed64(..) | Subst::WorldFixed64(..)));
    let rebuilt = |ours: Option<&[u8]>| {
        let mut builder = libretrv_entity::EntityBuilder::new(view.kind(), view.id());
        for component in view.components() {
            match ours {
                Some(ours) if component.wire() == wire => builder.push_raw(into, ours.to_vec()),
                _ => builder.push_raw(component.wire(), component.body().to_vec()),
            };
        }
        builder.assemble()
    };
    if at_offset || rebuilt(None) != entity.as_ref() {
        error!(
            service = service.part.id,
            component = format_args!("{wire:#x}"),
            "an entry's service does not take trvd's component; it keeps the captured one"
        );
        return None;
    }
    let mut ours = service.clone();
    ours.part.entity = Bytes::from(rebuilt(Some(body)));
    Some(ours)
}

/// The hub's `invasion` service as an invaded adventure world's: its path's `invasion_hub`
/// `kind`, its 0x18A `body`; `None` (logged) when it is not the hub's form.
fn invaded(service: &Part<ServiceEntity>, kind: &str, body: &[u8]) -> Option<Part<ServiceEntity>> {
    let path = (libretrv_entity::EntityView::parse(&service.part.entity).ok())
        .and_then(|view| Some(view.component(0)?.body().to_vec()))
        .and_then(|own| renamed_path(&own, crate::protocol::HUB_INVASION, kind));
    let swapped = path
        .and_then(|path| with_component(service, 0, &path))
        .and_then(|swapped| with_component(&swapped, crate::protocol::INVASION_COMPONENT, body));
    if swapped.is_none() {
        error!(
            service = service.part.id,
            "the hub's invasion service is not its form; no invasion is shown"
        );
    }
    swapped
}

/// `body` with its one length-prefixed string that ends in `end` ending in `/<kind>` in its place,
/// its length byte with it; `None` when no such string, or more than one, holds it, or a length
/// takes more than one byte.
fn renamed_path(body: &[u8], end: &str, kind: &str) -> Option<Vec<u8>> {
    let end = end.as_bytes();
    let found: Vec<(usize, usize)> = (0..body.len())
        .filter_map(|at| {
            let len = usize::from(*body.get(at)?);
            let text = body.get(at + 1..at + 1 + len)?;
            (len < 0x80 && text.ends_with(end)).then_some((at, len))
        })
        .collect();
    let [(at, len)] = found.as_slice() else {
        return None;
    };
    let text = &body[at + 1..at + 1 + len];
    let stem = &text[..=text.len() - end.len()];
    let path = [stem, kind.as_bytes()].concat();
    let path_len = u8::try_from(path.len()).ok().filter(|len| *len < 0x80)?;
    Some([&body[..*at], &[path_len], &path, &body[at + 1 + len..]].concat())
}

/// The block columns `reach` steps from `(x, z)` on the square around it, the column itself
/// for 0.
fn ring(x: i32, z: i32, reach: i32) -> impl Iterator<Item = (i32, i32)> {
    let side = -reach..=reach;
    side.clone()
        .flat_map(move |dx| side.clone().map(move |dz| (dx, dz)))
        .filter(move |(dx, dz)| dx.abs().max(dz.abs()) == reach)
        .map(move |(dx, dz)| (x + dx, z + dz))
}

/// The map column a spawn of the spawn burst stands in: that of its cell, fields 3 and 5, each 0
/// when left out ([`HubEntry::without_spawns_outside`]).
fn spawn_column(spawn: &wire::WorldSpawnEntity) -> [i32; 2] {
    libretrv_world::column_origin(spawn.cell_x.unwrap_or(0), spawn.cell_z.unwrap_or(0))
}

/// A plot of the entry's spawn burst (`libretrv_world::cornerstone`), which trvd spawns itself
/// with its own id ([`crate::protocol::plot_spawn`]): the captured 0x92 names the plot's
/// captured id, so the spawn is not replayed.
#[derive(Debug, Clone, PartialEq)]
pub struct CapturedPlot {
    /// Where it stands: its 0x92's lot origin (f1), floor (f2) and facing (f3).
    pub spec: PlotSpec,
    /// The path of the sign it shows, its 0x4A f0.
    pub sign: Option<String>,
    /// Whether the capture holds a cornerstone on it (an owner in f5, or a state other than 0):
    /// trvd serves its lot without the build (air from the floor up).
    pub claimed: bool,
}

/// The components of `spawn`: over its prefab, an update's (the entry's form A), else its own
/// entity's (form B); none when they do not read.
pub(crate) fn spawn_components(spawn: &wire::WorldSpawnEntity) -> Vec<ComponentView<'_>> {
    match spawn.asset_path.as_deref() {
        Some(_) => UpdateView::parse_lenient(&spawn.entity)
            .map(|view| view.components().to_vec())
            .unwrap_or_default(),
        None => EntityView::parse_lenient(&spawn.entity)
            .map(|view| view.components().to_vec())
            .unwrap_or_default(),
    }
}

/// The mob behaviour state machine, whose dialogue keys name the NPC (OBSERVED
/// `tutorial_npc_..._qubesly_scriptable_03_text_01` in Qubesly 03's).
const BRAIN_STATES: u64 = 0x302;
/// The quest marker, its NPC's quest step (OBSERVED Qubesly 04's `golden_thread_17_interact`).
const QUEST_MARKER: u64 = 0x7EE;

/// The sibling's brain (0x56) `view` with the NPC's home cell (f15) and facing (f26), its
/// fields the server keeps to itself left out as the official server's form A left them (OBSERVED:
/// its Qubeslys' 76-byte brains in session 20261205T162956Z, their form B's 111): `None`, the
/// prefab's brain, when a form-A sibling's fields, none of them the server's own, do not encode
/// back to its body.
fn brain_home(
    view: &ComponentView<'_>,
    form_a: bool,
    (cell, yaw): ([i32; 3], f32),
) -> Option<Vec<u8>> {
    if view.sections().len() > 1 {
        return None;
    }
    let fields: Vec<(u64, Val)> = (view.fields(0).into_iter())
        .map(|num| Some((num, view.get(0, num)?)))
        .collect::<Option<_>>()?;
    // A field the delta refuses as never sent is one the server keeps to itself; any other
    // refusal is a body trvd does not read right.
    let encode = |fields: &[(u64, Val)]| -> Option<(Vec<u8>, bool)> {
        let mut delta = Delta::new(view.wire()).ok()?;
        let mut kept_all = true;
        for (num, value) in fields {
            match delta.set(*num, value.clone()) {
                Ok(_) => {}
                Err(libretrv_entity::BuildError::NeverSent { .. }) => kept_all = false,
                Err(_) => return None,
            }
        }
        Some((delta.encode(), kept_all))
    };
    let (again, kept_all) = encode(&fields)?;
    if form_a && kept_all && again != view.body() {
        return None;
    }
    let mut own: Vec<(u64, Val)> = fields
        .into_iter()
        .filter(|(num, _)| ![BRAIN_HOME, BRAIN_FACING].contains(num))
        .collect();
    own.push((
        BRAIN_HOME,
        Val::Ints(cell.iter().map(|&v| i64::from(v)).collect()),
    ));
    own.push((BRAIN_FACING, Val::F32(yaw)));
    own.sort_by_key(|(num, _)| *num);
    encode(&own).map(|(body, _)| body)
}

/// The brain's home cell field (OBSERVED: each official hub Qubesly's the block it stands on,
/// `[64, 84, 89]` under the October hub's Qubesly 01 at y 85.001, `[64, 81, 89]` under the
/// December hub's, spawned at 81 and stood at 82).
const BRAIN_HOME: u64 = 15;
/// The brain's home facing field (OBSERVED: π for a Qubesly turned π, 0 for one unturned).
const BRAIN_FACING: u64 = 26;

/// `body` with each `from` made `to`, which must be as long so that no length before them
/// changes; `None` when they are not.
fn renamed(body: &[u8], from: &[u8], to: &[u8]) -> Option<Vec<u8>> {
    if from.len() != to.len() || from.is_empty() {
        return None;
    }
    let mut out = body.to_vec();
    let mut at = 0;
    while let Some(found) = out[at..]
        .windows(from.len())
        .position(|window| window == from)
    {
        let start = at + found;
        out[start..start + to.len()].copy_from_slice(to);
        at = start + to.len();
    }
    Some(out)
}

/// `core`, a spawn's 0x0 body, with its prefab path `from` (f0, its first field: tag 0x08 and a
/// one-byte length) made `to`; `None` when it does not begin with `from`.
fn with_path(core: &[u8], from: &str, to: &str) -> Option<Vec<u8>> {
    let (&tag, &len) = (core.first()?, core.get(1)?);
    let len = usize::from(len);
    let to_len = u8::try_from(to.len()).ok().filter(|&len| len < 0x80)?;
    if tag != 0x08 || len != from.len() || len >= 0x80 {
        return None;
    }
    let path = core.get(2..2 + len)?;
    if !path.eq_ignore_ascii_case(from.as_bytes()) {
        return None;
    }
    let mut out = vec![0x08, to_len];
    out.extend_from_slice(to.as_bytes());
    out.extend_from_slice(&core[2 + len..]);
    Some(out)
}

/// A hub NPC's place where trvd holds no floor for it ([`HubEntry::with_npcs`]): its row's, on the
/// block under it, its feet 0.001 over that block's top as every hub NPC's of the October and
/// November hubs.
#[must_use]
pub fn as_placed(at: [f32; 3]) -> ([f32; 3], [i32; 3]) {
    let [x, y, z] = at;
    (
        at,
        [
            x.floor() as i32,
            (y - 0.001).round() as i32 - 1,
            z.floor() as i32,
        ],
    )
}

/// The prefab `spawn` brings: its asset path in form A, its own 0x0 f0 in form B.
pub(crate) fn spawn_prefab(spawn: &wire::WorldSpawnEntity) -> Option<String> {
    if let Some(path) = &spawn.asset_path {
        return Some(path.clone());
    }
    let components = spawn_components(spawn);
    let own = components.iter().find(|view| view.wire() == 0)?;
    match own.get(0, 0) {
        Some(Val::Str(prefab)) => Some(prefab),
        _ => None,
    }
}

/// `spawn` without the per-player flags its 0x316 f0 holds ([`HubEntry::without_stale_flags`]),
/// every other component and its body's other fields as captured: in form A its
/// override of 0x316 then leaves the prefab's empty map as it is, in form B its whole body holds
/// none. `None` when it holds none, it does not frame back to its captured bytes, its flags do not
/// read, or a substitution sits at an offset of its field 1 (the bytes after the map move).
fn without_flags(part: &Part<wire::WorldSpawnEntity>) -> Option<Part<wire::WorldSpawnEntity>> {
    use libretrv_entity::{EntityBuilder, UpdateBuilder};
    let wire = libretrv_content::tables::VISIBILITY_FLAG_COMPONENT;
    let at_offset =
        |subst: &Subst| matches!(subst, Subst::EntityFixed64(..) | Subst::WorldFixed64(..));
    if part.subst.iter().any(at_offset) {
        return None;
    }
    let spawn = &part.part;
    let form_a = spawn.asset_path.is_some();
    let (header, components) = if form_a {
        let view = UpdateView::parse_lenient(&spawn.entity).ok()?;
        (None, view.components().to_vec())
    } else {
        let view = EntityView::parse_lenient(&spawn.entity).ok()?;
        (Some((view.kind(), view.id())), view.components().to_vec())
    };
    let flags = components.iter().find(|view| view.wire() == wire)?;
    let held = |value: Option<Val>| match value {
        Some(Val::Map(entries) | Val::Entries(entries)) => !entries.is_empty(),
        _ => false,
    };
    if !held(flags.get(0, 0)) || flags.sections().len() > 1 {
        return None;
    }
    let kept: Vec<(u64, Val)> = (flags.fields(0).into_iter())
        .filter(|&num| num != 0)
        .map(|num| Some((num, flags.get(0, num)?)))
        .collect::<Option<_>>()?;
    let body = if form_a {
        let mut delta = Delta::new(wire).ok()?;
        for (num, value) in kept {
            delta.set(num, value).ok()?;
        }
        delta.encode()
    } else {
        let mut body = Body::new(wire).ok()?;
        for (num, value) in kept {
            body.set(num, value).ok()?;
        }
        body.encode()
    };
    let rebuilt = |ours: Option<&[u8]>| {
        let bodies = components.iter().map(|view| match ours {
            Some(ours) if view.wire() == wire => (wire, ours.to_vec()),
            _ => (view.wire(), view.body().to_vec()),
        });
        match header {
            Some((kind, id)) => {
                let mut entity = EntityBuilder::new(kind, id);
                bodies.for_each(|(wire, body)| _ = entity.push_raw(wire, body));
                entity.assemble()
            }
            None => {
                let mut run = UpdateBuilder::new();
                bodies.for_each(|(wire, body)| _ = run.push_raw(wire, body));
                run.bytes()
            }
        }
    };
    if rebuilt(None) != spawn.entity.as_ref() {
        return None;
    }
    let mut ours = part.clone();
    ours.part.entity = Bytes::from(rebuilt(Some(&body)));
    Some(ours)
}

/// Where in a spawn's field 1 its transform (0x2E) keeps its position, f0's three floats, and its
/// facing, f6's four, when it has one: their byte offsets. Field 1 is a component list in form A
/// and an entity in form B, each component `[kind][length][body]`; a transform body is read as
/// far as its fixed arrays and bare values go (OBSERVED: every captured transform starts with f0
/// as `0C 34` and its 12 bytes). `None` without such a position.
fn transform_offsets(blob: &[u8], form_b: bool) -> Option<(usize, Option<usize>)> {
    let uleb = |blob: &[u8], at: &mut usize| {
        let (value, len) = libretrv_content::varint::read_uleb(blob.get(*at..)?).ok()?;
        *at += len;
        Some(value)
    };
    let mut at = 0;
    if form_b {
        at = 1;
        uleb(blob, &mut at)?;
        uleb(blob, &mut at)?;
    }
    let body = loop {
        let kind = uleb(blob, &mut at)?;
        let len = usize::try_from(uleb(blob, &mut at)?).ok()?;
        let end = at.checked_add(len).filter(|end| *end <= blob.len())?;
        if kind == crate::protocol::TRANSFORM_COMPONENT {
            break at..end;
        }
        at = end;
    };
    let (mut position, mut facing) = (None, None);
    let mut at = body.start;
    while at < body.end {
        let token = uleb(blob, &mut at)?;
        let (number, wire) = (token >> 4, token & 0xF);
        match wire {
            0 | 2 => {
                uleb(blob, &mut at)?;
            }
            4 => at += 4,
            6 => at += 8,
            8 => at += usize::try_from(uleb(blob, &mut at)?).ok()?,
            0xC => {
                let tag = uleb(blob, &mut at)?;
                let size = match tag & 0xF {
                    4 => 4,
                    6 => 8,
                    _ => return position.map(|p| (p, facing)),
                };
                let count = usize::try_from(tag >> 4).ok()?;
                match (number, tag) {
                    (0, 0x34) => position = Some(at),
                    (6, 0x44) => facing = Some(at),
                    _ => {}
                }
                at += size * count;
            }
            // An object or the end: nothing further is read.
            _ => break,
        }
    }
    (at <= body.end).then_some(())?;
    position.map(|p| (p, facing))
}

/// Which way `spawn` faces: its transform's yaw, radians, else none.
fn spawn_yaw(spawn: &wire::WorldSpawnEntity) -> Option<f32> {
    let (_, facing) = transform_offsets(&spawn.entity, spawn.asset_path.is_none())?;
    let floats = spawn.entity.get(facing?..facing? + 16)?;
    let float = |i: usize| f32::from_le_bytes(std::array::from_fn(|b| floats[i * 4 + b]));
    Some(2.0 * float(1).atan2(float(3)))
}

/// Where `spawn` stands: its transform's position, else none.
pub(crate) fn spawn_position(spawn: &wire::WorldSpawnEntity) -> Option<[f32; 3]> {
    let (at, _) = transform_offsets(&spawn.entity, spawn.asset_path.is_none())?;
    let floats = spawn.entity.get(at..at + 12)?;
    Some(std::array::from_fn(|i| {
        f32::from_le_bytes([
            floats[i * 4],
            floats[i * 4 + 1],
            floats[i * 4 + 2],
            floats[i * 4 + 3],
        ])
    }))
}

/// `spawn` standing at `position`, facing `yaw` when given and its transform holds a facing:
/// the transform's floats written in place, so that no byte moves (a captured entity id at an
/// offset of field 1 stays where it is), and its cell fields that of the position. `None` when
/// its transform has no position to write.
fn spawn_moved(
    spawn: &wire::WorldSpawnEntity,
    position: [f32; 3],
    yaw: Option<f32>,
) -> Option<wire::WorldSpawnEntity> {
    let (at, facing) = transform_offsets(&spawn.entity, spawn.asset_path.is_none())?;
    let mut blob = spawn.entity.to_vec();
    for (i, value) in position.iter().enumerate() {
        blob[at + i * 4..at + i * 4 + 4].copy_from_slice(&value.to_le_bytes());
    }
    if let (Some(at), Some(yaw)) = (facing, yaw) {
        for (i, value) in crate::protocol::yaw_quaternion(yaw).iter().enumerate() {
            blob[at + i * 4..at + i * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
    }
    let [x, y, z] = crate::protocol::cell_origin(position).map(|v| (v != 0).then_some(v));
    Some(wire::WorldSpawnEntity {
        entity: blob.into(),
        cell_x: x,
        cell_y: y,
        cell_z: z,
        ..spawn.clone()
    })
}

/// The prefabs of the old plaza's own look, which no NPC or station is: its signs, decorations,
/// banners and guide arrows. A spawn of one with no marker of the plaza blueprint is left out
/// ([`HubEntry::on_plaza`]; ours).
const PLAZA_DECOR: [&str; 4] = [
    "placeable/sign/",
    "placeable/deco/",
    "placeable/block/",
    "npc/hub/arrow_",
];

/// How far from where it stood a spawn of the entry is put on the plaza's floor, in blocks
/// ([`HubEntry::on_plaza`]; ours).
const FLOOR_REACH: i32 = 24;

/// The Title Registrar and the featured-biome props that stand around it (OBSERVED, the hub
/// entries: 13 props within about 15 blocks of it), for which the plaza blueprint holds no marker
/// (FACT): on the plaza they keep their place by it, wherever its marker puts it
/// ([`HubEntry::on_plaza`]; ours).
const TITLE_REGISTRAR: &str = "npc/merchant_hub_titles";
const BIOME_PROPS: &str = "placeable/hub/biome_rotation_";

/// The Title Registrar's move onto its plaza marker ([`HubEntry::on_plaza`]): from where the entry
/// stands it, to the marker, turned `quarters` quarter turns.
#[derive(Debug, Clone, Copy)]
struct RegistrarMove {
    from: [f32; 3],
    to: [f32; 3],
    quarters: u8,
}

impl RegistrarMove {
    /// Where a spawn standing at `at` and facing `yaw` stands and faces after the same move.
    fn of(self, at: [f32; 3], yaw: Option<f32>) -> ([f32; 3], Option<f32>) {
        let [dx, dy, dz] = [0, 1, 2].map(|i| at[i] - self.from[i]);
        // A yaw of a quarter turn takes +x to −z (`crate::protocol::yaw_quaternion`).
        let (dx, dz) = match self.quarters {
            1 => (dz, -dx),
            2 => (-dx, -dz),
            3 => (-dz, dx),
            _ => (dx, dz),
        };
        let turn = f32::from(self.quarters) * std::f32::consts::FRAC_PI_2;
        let yaw = yaw.map(|yaw| (yaw + turn).rem_euclid(std::f32::consts::TAU));
        ([self.to[0] + dx, self.to[1] + dy, self.to[2] + dz], yaw)
    }
}

/// What [`HubEntry::on_plaza`] did with the entry's spawns, by counts, and the markers of the
/// plaza blueprint no spawn took.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlazaPlacement {
    /// Spawns stood on a marker of their prefab.
    pub on_markers: usize,
    /// Spawns in the plaza put on its floor.
    pub on_floor: usize,
    /// Spawns in the plaza left out: the old plaza's look, or no floor within reach.
    pub left_out: usize,
    /// The markers no spawn took, which the hub places as its objects.
    pub objects: Vec<libretrv_world::ObjectSpec>,
    /// Markers left out: their prefab is no prefab of the install's.
    pub unknown_markers: usize,
    /// The entry's spawn point, when it has one.
    pub spawn: Option<[f32; 3]>,
    /// Whether it stands on the plaza's floor.
    pub spawn_stands: bool,
}

impl fmt::Display for PlazaPlacement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} spawns of the entry on the blueprint's markers of their prefab, {} put on its \
             floor, {} left out; {} markers placed as the hub's objects, {} of unknown prefabs \
             left out; the spawn point {} stands on its floor: {}",
            self.on_markers,
            self.on_floor,
            self.left_out,
            self.objects.len(),
            self.unknown_markers,
            self.spawn.map_or_else(
                || "(none)".to_owned(),
                |[x, y, z]| format!("({x}, {y}, {z})")
            ),
            if self.spawn_stands { "yes" } else { "no" }
        )
    }
}

/// The plot `spawn` brings: `None` for a spawn of anything else, an error for a plot whose 0x92
/// does not read or whose transform does not stand where its 0x92 puts it ([`PlotSpec::stand`]).
pub(crate) fn captured_plot(
    spawn: &wire::WorldSpawnEntity,
) -> Option<Result<CapturedPlot, &'static str>> {
    let components: Vec<ComponentView<'_>> = match spawn.asset_path.as_deref() {
        None => EntityView::parse_lenient(&spawn.entity)
            .ok()?
            .components()
            .to_vec(),
        Some(crate::protocol::PLOT_PREFAB) => UpdateView::parse_lenient(&spawn.entity)
            .ok()?
            .components()
            .to_vec(),
        Some(_) => return None,
    };
    let find = |wire| components.iter().find(|view| view.wire() == wire);
    let plot = find(crate::protocol::PLOT_COMPONENT)?;
    let (origin, floor, facing) = match libretrv_entity::plot_lot(plot) {
        Ok(lot) => lot,
        Err(error) => return Some(Err(error)),
    };
    let spec = PlotSpec {
        origin,
        floor,
        facing,
    };
    let stands = match find(libretrv_entity::wires::TRANSFORM).and_then(|view| view.get(0, 0)) {
        Some(Val::Floats(at)) => {
            at.len() == 3
                && at
                    .iter()
                    .zip(spec.stand())
                    .all(|(a, b)| (a - b).abs() < 0.05)
        }
        _ => false,
    };
    if !stands {
        return Some(Err("its transform stands elsewhere than its lot's edge"));
    }
    let sign = match find(crate::protocol::SIGN_COMPONENT).and_then(|view| view.get(0, 0)) {
        Some(Val::Str(path)) => Some(path),
        _ => None,
    };
    let owned = match plot.get(1, 0) {
        Some(Val::Obj(info)) => !matches!(info.get(0, 5), None | Some(Val::Int(0) | Val::I64(0))),
        _ => false,
    };
    let state = plot.get(1, 1);
    let claimed = owned || state.is_some_and(|state| state != Val::Int(0));
    Some(Ok(CapturedPlot {
        spec,
        sign,
        claimed,
    }))
}

/// Where each message of a phase comes from, in the order the entry sends them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    Descriptor,
    Service(usize),
    Notice(usize),
    Permission,
    Spawn(usize),
    Captured(usize),
    Own,
}

/// What the hub entry holds, by counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct HubEntrySummary {
    /// Whether `WORLD_DATA` is held as its struct, the world's descriptor.
    pub descriptor: bool,
    /// Whether a service holds trvd's atlas in place of the captured one (module docs).
    pub atlas: bool,
    /// The services held as [`ServiceEntity`].
    pub services: usize,
    /// The notices held as their struct.
    pub notices: usize,
    /// Whether the permission state is held as its struct.
    pub permission: bool,
    /// The spawns held as their struct.
    pub spawns: usize,
    /// Of those, the plots trvd spawns itself ([`HubEntry::plots`]).
    pub plots: usize,
    /// The messages held as captured.
    pub captured: usize,
    /// Of those, the messages of the typed kinds (module docs) that do not read as their struct:
    /// a second `WORLD_DATA` or permission state too.
    pub untyped: usize,
}

impl fmt::Display for HubEntrySummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}, {} services ({}), {} notices, {}, {} spawns held typed ({} plots); {} messages \
             as captured ({} of a typed kind)",
            if self.descriptor {
                "the descriptor"
            } else {
                "no descriptor"
            },
            self.services,
            if self.atlas {
                "trvd's atlas"
            } else {
                "no atlas"
            },
            self.notices,
            if self.permission {
                "the permission state"
            } else {
                "no permission state"
            },
            self.spawns,
            self.plots,
            self.captured,
            self.untyped
        )
    }
}

/// The hub entry: the parts of a captured entry as a world model, the players trvd builds
/// into it and the class they start in (module docs).
#[derive(Clone)]
pub struct HubEntry {
    /// `WORLD_DATA`, when the file's first one reads typed.
    descriptor: Option<Part<wire::WorldData>>,
    services: Vec<Part<ServiceEntity>>,
    notices: Vec<wire::WorldLocalizedNotice>,
    /// `WORLD_PERMISSION_STATE`, when the file's first one reads typed.
    permission: Option<Part<wire::WorldPermissionState>>,
    spawn_burst: Vec<Part<wire::WorldSpawnEntity>>,
    /// The plots of the spawn burst, which the script leaves out.
    plots: Vec<CapturedPlot>,
    /// The messages no part holds, as captured.
    captured: Vec<Captured>,
    /// The own `WORLD_LOCAL_PLAYER_LOADED`, without field 2.
    own: Part<wire::WorldLocalPlayerLoaded>,
    /// Per phase (map data, world data, after `WORLD_READY`), the order of the messages.
    script: [Vec<Slot>; 3],
    /// The entity id the capture gave the player.
    captured_own: u64,
    /// Every entity id at a place the file names, the own one included.
    entities: HashSet<u64>,
    highest_entity_id: u64,
    players: Arc<PlayerBuilder>,
    starter: Option<i64>,
    /// The new-account start a fresh account is put on ([`HubEntry::with_new_start`]).
    new_start: Option<NewStart>,
    /// The Daily Bonus service's index in `services` and it on each weekday ([`daily_bonus_days`]).
    daily_bonus: Option<(usize, Vec<Part<ServiceEntity>>)>,
    /// The contests service's index in `services` ([`service_taking`]).
    contests: Option<usize>,
    /// The `challengeservice` service's index in `services` ([`service_taking`]).
    challenge: Option<usize>,
    /// The `worldpermissions` service's index in `services` ([`service_taking`]).
    permissions: Option<usize>,
    /// The `scheduledeventservice`'s index in `services` ([`service_taking`]).
    schedule: Option<usize>,
    summary: HubEntrySummary,
}

impl fmt::Debug for HubEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HubEntry")
            .field("summary", &self.summary)
            .field("entities", &self.entities.len())
            .field("players", &self.players.classes().count())
            .field("starter_class", &self.starter)
            .finish_non_exhaustive()
    }
}

/// The parts [`HubEntry::new`] collects, before the own line joins them.
#[derive(Default)]
struct Parts {
    descriptor: Option<Part<wire::WorldData>>,
    services: Vec<Part<ServiceEntity>>,
    notices: Vec<wire::WorldLocalizedNotice>,
    permission: Option<Part<wire::WorldPermissionState>>,
    spawn_burst: Vec<Part<wire::WorldSpawnEntity>>,
    captured: Vec<Captured>,
    /// Whether the first `WORLD_DATA` and permission state came by.
    seen_descriptor: bool,
    seen_permission: bool,
    untyped: usize,
}

impl Parts {
    /// Takes in one message of the file: as its part where it reads as one, else as captured.
    fn add(&mut self, captured: &Captured) -> Slot {
        let typed = match captured.message.type_id {
            wire::WorldData::TYPE_ID if !self.seen_descriptor => {
                self.seen_descriptor = true;
                Part::read(captured).map(|part| {
                    self.descriptor = Some(part);
                    Slot::Descriptor
                })
            }
            wire::WorldPermissionState::TYPE_ID if !self.seen_permission => {
                self.seen_permission = true;
                Part::read(captured).map(|part| {
                    self.permission = Some(part);
                    Slot::Permission
                })
            }
            // A second one of the two the entry has once: kept as captured.
            wire::WorldData::TYPE_ID | wire::WorldPermissionState::TYPE_ID => None,
            wire::WorldServiceState::TYPE_ID => Part::read(captured).map(|part| {
                self.services.push(part);
                Slot::Service(self.services.len() - 1)
            }),
            wire::WorldLocalizedNotice::TYPE_ID => Part::read(captured).map(|part| {
                self.notices.push(part.part);
                Slot::Notice(self.notices.len() - 1)
            }),
            wire::WorldSpawnEntity::TYPE_ID => Part::read(captured).map(|part| {
                self.spawn_burst.push(part);
                Slot::Spawn(self.spawn_burst.len() - 1)
            }),
            _ => return self.keep(captured),
        };
        typed.unwrap_or_else(|| {
            self.untyped += 1;
            self.keep(captured)
        })
    }

    /// Keeps `captured` as captured.
    fn keep(&mut self, captured: &Captured) -> Slot {
        self.captured.push(captured.clone());
        Slot::Captured(self.captured.len() - 1)
    }
}

impl HubEntry {
    /// The hub entry of the shared entry file `file` (`trv-world-entry/2`, read by
    /// [`CapturedEntryContent`]), with players built by `players`; with `starter` (a wire number) a
    /// new player starts in that class and owns it alone (`world.starter_class`).
    ///
    /// # Errors
    ///
    /// [`HubEntryError::NotShared`] for a `trv-world-entry/1` file;
    /// [`HubEntryError::UnknownStarter`] for a starter class the builder lacks;
    /// [`HubEntryError::OwnLine`] when the own `WORLD_LOCAL_PLAYER_LOADED` does not read as its
    /// struct, encodes otherwise, carries another substitution than its entity id, or holds a
    /// field the struct does not name below field 3.
    pub fn new(
        file: &CapturedEntryContent,
        players: Arc<PlayerBuilder>,
        starter: Option<i64>,
    ) -> Result<Self, HubEntryError> {
        if !file.is_shared() {
            return Err(HubEntryError::NotShared);
        }
        if let Some(starter) = starter
            && !players.classes().any(|class| class == starter)
        {
            return Err(HubEntryError::UnknownStarter(starter));
        }
        let mut parts = Parts::default();
        let mut own = None;
        let mut script: [Vec<Slot>; 3] = Default::default();
        for (phase, messages) in file.phases().iter().enumerate() {
            for (at, captured) in messages.iter().enumerate() {
                let slot = if phase == PLAYER_LOADED && file.own_line() == Some(at) {
                    let line = Part::<wire::WorldLocalPlayerLoaded>::read(captured)
                        .filter(|line| {
                            line.part.own_entity.is_none()
                                && line
                                    .part
                                    .unknown_fields
                                    .iter()
                                    .all(|field| field.num > OWN_ENTITY_FIELD)
                        })
                        .ok_or(HubEntryError::OwnLine)?;
                    own = Some(line);
                    Slot::Own
                } else {
                    parts.add(captured)
                };
                script[phase].push(slot);
            }
        }
        // A shared file marks its own line (CapturedEntryContent::load refuses one that does not).
        let own = own.ok_or(HubEntryError::OwnLine)?;
        let mut atlas = false;
        for service in &mut parts.services {
            if let Some(ours) = with_trvds_atlas(service) {
                *service = ours;
                atlas = true;
            }
        }
        let daily_bonus = daily_bonus_days(&parts.services);
        let contests = service_taking(&parts.services, CONTESTS);
        let challenge = service_taking(&parts.services, CHALLENGE);
        let permissions = service_taking(&parts.services, PERMISSIONS);
        let schedule = service_taking(&parts.services, SCHEDULE);
        let mut plots = Vec::new();
        for phase in &mut script {
            phase.retain(|slot| {
                let Slot::Spawn(at) = *slot else {
                    return true;
                };
                match parts
                    .spawn_burst
                    .get(at)
                    .and_then(|part| captured_plot(&part.part))
                {
                    None => return true,
                    Some(Ok(plot)) => plots.push(plot),
                    Some(Err(reason)) => warn!(reason, "an entry's plot is left out"),
                }
                false
            });
        }
        let summary = HubEntrySummary {
            descriptor: parts.descriptor.is_some(),
            atlas,
            services: parts.services.len(),
            notices: parts.notices.len(),
            permission: parts.permission.is_some(),
            spawns: parts.spawn_burst.len(),
            plots: plots.len(),
            captured: parts.captured.len(),
            untyped: parts.untyped,
        };
        Ok(Self {
            descriptor: parts.descriptor,
            services: parts.services,
            notices: parts.notices,
            permission: parts.permission.map(opened),
            spawn_burst: parts.spawn_burst,
            plots,
            captured: parts.captured,
            own,
            script,
            captured_own: file.own_entity(),
            entities: file.entities().clone(),
            highest_entity_id: file.max_entity_id(),
            players,
            starter,
            new_start: None,
            daily_bonus,
            contests,
            challenge,
            permissions,
            schedule,
            summary,
        })
    }

    /// The entry of another hub's shared entry file `file` (the geode hub's), with this entry's
    /// players and starter class: the same players enter it.
    ///
    /// # Errors
    ///
    /// As [`HubEntry::new`].
    pub fn sibling(&self, file: &CapturedEntryContent) -> Result<Self, HubEntryError> {
        Self::new(file, Arc::clone(&self.players), self.starter)
    }

    /// The entry trvd's tests serve: a synthetic shared entry whose players the synthetic
    /// builder builds ([`PlayerBuilder::synthetic`]), with nothing of an install or a capture in
    /// it.
    ///
    /// # Errors
    ///
    /// [`HubEntryError::UnknownStarter`] for a starter class outside
    /// [`crate::world::classes::CLASS_NUMBERS`].
    pub fn synthetic(starter_class: Option<i64>) -> Result<Self, HubEntryError> {
        Self::synthetic_with(PlayerBuilder::synthetic(), starter_class)
    }

    /// [`HubEntry::synthetic`] with `players` as its builder, for tests that give the players
    /// made-up content of their own (the look of gear among it).
    ///
    /// # Errors
    ///
    /// As [`HubEntry::synthetic`].
    pub fn synthetic_with(
        players: PlayerBuilder,
        starter_class: Option<i64>,
    ) -> Result<Self, HubEntryError> {
        Self::new(&synthetic_file(), Arc::new(players), starter_class)
    }

    /// The entry with a service `name` of entity `id` besides its own, an empty 0x0 its one
    /// component (sent nowhere: for tests of what the world host looks up among the services).
    #[cfg(test)]
    #[must_use]
    pub(crate) fn with_service(mut self, id: u64, name: &str) -> Self {
        let mut entity = libretrv_entity::EntityBuilder::new(0x36, id.cast_signed());
        entity.push_raw(0x0, Vec::new());
        self.services.push(Part {
            part: ServiceEntity {
                id,
                name: Some(name.to_owned()),
                entity: entity.assemble().into(),
            },
            subst: Vec::new(),
        });
        self
    }

    /// The entry with `message` kept as captured, sent with the world data (for tests).
    #[cfg(test)]
    #[must_use]
    pub(crate) fn with_sent(mut self, message: RawMessage) -> Self {
        let subst = Vec::new();
        self.captured.push(Captured { message, subst });
        self.script[WORLD_DATA].push(Slot::Captured(self.captured.len() - 1));
        self
    }

    /// The entry with `spawn` in its spawn burst, sent nowhere (for tests of what the world host
    /// looks up among its spawns: a merchant's).
    #[cfg(test)]
    #[must_use]
    pub(crate) fn with_spawn(mut self, spawn: wire::WorldSpawnEntity) -> Self {
        self.spawn_burst.push(Part {
            part: spawn,
            subst: Vec::new(),
        });
        self
    }

    /// The entry with a service of entity `id`, `entity`, sent first after `WORLD_READY` (for
    /// tests of a service trvd changes).
    #[cfg(test)]
    #[must_use]
    pub(crate) fn with_sent_service(mut self, id: u64, entity: Bytes) -> Self {
        let service = ServiceEntity {
            id,
            name: None,
            entity,
        };
        let subst = Vec::new();
        self.services.push(Part {
            part: service,
            subst,
        });
        let at = Slot::Service(self.services.len() - 1);
        self.script[PLAYER_LOADED].insert(0, at);
        self.daily_bonus = daily_bonus_days(&self.services);
        self.contests = service_taking(&self.services, CONTESTS);
        self.challenge = service_taking(&self.services, CHALLENGE);
        self.permissions = service_taking(&self.services, PERMISSIONS);
        self.schedule = service_taking(&self.services, SCHEDULE);
        self
    }

    /// The entry without those of its services named in `names` (what a club's world's entry
    /// leaves out, `crate::protocol::clubs::hub_services_left_out`), every other part in its
    /// place.
    #[must_use]
    pub fn without_services(mut self, names: &[&str]) -> Self {
        let left_out = |service: &Part<ServiceEntity>| {
            let name = service.part.name.as_deref();
            name.is_some_and(|name| names.contains(&name))
        };
        if !self.services.iter().any(left_out) {
            return self;
        }
        // Each service's index once the others are left out, `None` for one left out.
        let mut moved = Vec::with_capacity(self.services.len());
        let mut kept = Vec::with_capacity(self.services.len());
        for service in std::mem::take(&mut self.services) {
            if left_out(&service) {
                moved.push(None);
            } else {
                moved.push(Some(kept.len()));
                kept.push(service);
            }
        }
        self.summary.services = kept.len();
        self.services = kept;
        for phase in &mut self.script {
            phase.retain_mut(|slot| match slot {
                Slot::Service(at) => match moved.get(*at).copied().flatten() {
                    Some(to) => {
                        *at = to;
                        true
                    }
                    None => false,
                },
                _ => true,
            });
        }
        // Found again where the entry had them (as an adventure world's entry looks).
        let services = &self.services;
        self.daily_bonus = (self.daily_bonus.take()).and_then(|_| daily_bonus_days(services));
        self.contests = (self.contests).and_then(|_| service_taking(services, CONTESTS));
        self.challenge = (self.challenge).and_then(|_| service_taking(services, CHALLENGE));
        self.permissions = (self.permissions).and_then(|_| service_taking(services, PERMISSIONS));
        self.schedule = (self.schedule).and_then(|_| service_taking(services, SCHEDULE));
        self
    }

    /// The entry with `services` sent after its own services (a club's world's,
    /// `crate::protocol::clubs::ClubWorldServices`).
    #[must_use]
    pub fn with_services(mut self, services: Vec<ServiceEntity>) -> Self {
        for service in services {
            self.services.push(Part {
                part: service,
                subst: Vec::new(),
            });
            let at = Slot::Service(self.services.len() - 1);
            let phase = &mut self.script[PLAYER_LOADED];
            let after = phase
                .iter()
                .rposition(|slot| matches!(slot, Slot::Service(_)))
                .map(|last| last + 1)
                .or_else(|| phase.iter().position(|slot| matches!(slot, Slot::Own)))
                .unwrap_or(phase.len());
            phase.insert(after, at);
            self.summary.services += 1;
        }
        self
    }

    /// What the entry holds, by counts.
    #[must_use]
    pub fn summary(&self) -> HubEntrySummary {
        self.summary
    }

    /// The entry without the entities of its spawn burst that stand in a map column `keep` does
    /// not keep (it takes the column's origin), and how many it left out. The hub's generated
    /// ground replaces the captured ground behind the plaza, so the captured entities standing
    /// there would float or sink: trvd leaves them out (docs/worldgen.md section 1; 107 of the
    /// hub capture's 385, OBSERVED with `private_plaza_measurements`, now in
    /// `git show b002672c:crates/troved/src/world/columns.rs`). An entity's column is that
    /// of its cell, `WORLD_SPAWN_ENTITY` fields 3 and 5, each 0 when left out (OBSERVED: the cell
    /// is the 16-block cell of the entity's position, docs/research/s7-spawn-and-chat.md section
    /// 3.1). A spawn of a prefab `spared` names (the golden thread's hub NPCs, whom the quest line
    /// needs) stays there, standing where `stand` puts it. Every other message stays where it is;
    /// so do the plots in kept columns.
    #[must_use]
    pub fn without_spawns_outside(
        &self,
        keep: impl Fn([i32; 2]) -> bool,
        spared: impl Fn(&str) -> bool,
        stand: impl Fn([f32; 3]) -> [f32; 3],
    ) -> (Self, usize) {
        let spares =
            |spawn: &wire::WorldSpawnEntity| spawn_prefab(spawn).is_some_and(|path| spared(&path));
        let (mut entry, left_out) =
            self.without_spawns_where(|spawn| !keep(spawn_column(spawn)) && !spares(spawn));
        for part in &mut entry.spawn_burst {
            if keep(spawn_column(&part.part)) || !spares(&part.part) {
                continue;
            }
            let Some(at) = spawn_position(&part.part) else {
                continue;
            };
            let stood = stand(at);
            if (stood[1] - at[1]).abs() > 0.01
                && let Some(moved) = spawn_moved(&part.part, stood, None)
            {
                part.part = moved;
            }
        }
        entry.plots.retain(|plot| keep(plot.spec.origin));
        (entry, left_out)
    }

    /// The entry without the garden plants' upkeep entities of its spawn burst that stand in the
    /// lot of one of its plots, which trvd serves empty (`HubModel::clear_lots`; OBSERVED: the
    /// hub capture's 60), and how many it left out: an entity holding the
    /// gardening plant component 0x3A2, or one over a prefab `upkeep` takes (the capture's 60 name
    /// no prefab and hold 0x3A2).
    #[must_use]
    pub fn without_lot_gardens(&self, upkeep: impl Fn(&str) -> bool) -> (Self, usize) {
        let lots: Vec<[i32; 2]> = self.plots.iter().map(|plot| plot.spec.origin).collect();
        let holds = |spawn: &wire::WorldSpawnEntity| {
            EntityView::parse_lenient(&spawn.entity).is_ok_and(|entity| {
                let wire = libretrv_content::tables::UPKEEP_COMPONENT;
                entity.components().iter().any(|view| view.wire() == wire)
            })
        };
        let tends = |spawn: &wire::WorldSpawnEntity| {
            spawn.asset_path.as_deref().is_some_and(&upkeep) || holds(spawn)
        };
        self.without_spawns_where(|spawn| lots.contains(&spawn_column(spawn)) && tends(spawn))
    }

    /// How the first marker of [`TITLE_REGISTRAR`] among `markers` moves the entry's Title
    /// Registrar, as [`HubEntry::on_plaza`] puts it there; `None` without either.
    fn registrar_on(&self, markers: &[libretrv_world::ObjectSpec]) -> Option<RegistrarMove> {
        let marker =
            (markers.iter()).find(|marker| marker.path.eq_ignore_ascii_case(TITLE_REGISTRAR))?;
        let spawn = (self.spawn_burst.iter())
            .map(|part| &part.part)
            .find(|spawn| {
                spawn_prefab(spawn)
                    .is_some_and(|prefab| prefab.eq_ignore_ascii_case(TITLE_REGISTRAR))
            })?;
        let to_yaw = crate::protocol::placed_object_yaw(marker.rotation);
        let turn = to_yaw - spawn_yaw(spawn).unwrap_or(to_yaw);
        let quarters = (turn / std::f32::consts::FRAC_PI_2).round().rem_euclid(4.0) as u8;
        Some(RegistrarMove {
            from: spawn_position(spawn)?,
            to: crate::protocol::placed_object_position(marker.cell.to_array()),
            quarters,
        })
    }

    /// The entry with its spawns stood on the hub's plaza blueprint (`libretrv_world::hub_plaza`)
    /// and what it did ([`PlazaPlacement`]). `markers` are the blueprint's objects, `covers`
    /// whether a block column is the plaza's, `stands` whether a body stands in a cell (air there
    /// and over it, a block under it), `ground` the plaza's ground height and `known` whether a
    /// prefab is the install's. Each spawn of the burst with a position:
    ///
    /// - stands on a marker of its prefab no other spawn took, facing the marker's way (ours: the
    ///   blueprint marks the official station and NPC spots; the spawn keeps its captured parts,
    ///   such as a merchant's catalogs);
    /// - a featured-biome prop keeps its place by the Title Registrar, turned as its marker turns
    ///   it, and stands on the floor nearest that place (ours);
    /// - else, in the plaza, one of the old plaza's look (its signs, decorations, banners and
    ///   guide arrows) is left out, and any other stands on the nearest cell of the floor within
    ///   24 blocks, one or two cells over the ground, that no marker or other spawn holds (ours),
    ///   or is left out;
    /// - else it stays where it is.
    ///
    /// The markers no spawn took are the hub's objects to place, those of a prefab the install
    /// lacks left out. Every other message stays as it is.
    #[must_use]
    pub fn on_plaza(
        &self,
        markers: &[libretrv_world::ObjectSpec],
        covers: impl Fn(i32, i32) -> bool,
        stands: impl Fn([i32; 3]) -> bool,
        ground: i32,
        known: impl Fn(&str) -> bool,
    ) -> (Self, PlazaPlacement) {
        let mut placement = PlazaPlacement::default();
        let mut free: Vec<Option<&libretrv_world::ObjectSpec>> = markers.iter().map(Some).collect();
        let mut taken: HashSet<[i32; 3]> = markers
            .iter()
            .map(|marker| marker.cell.to_array())
            .collect();
        let mut entry = self.clone();
        let mut gone: HashSet<usize> = HashSet::new();
        let registrar = self.registrar_on(markers);
        for (index, part) in entry.spawn_burst.iter_mut().enumerate() {
            let spawn = &part.part;
            let Some(position) = spawn_position(spawn) else {
                continue;
            };
            let prefab = spawn_prefab(spawn).unwrap_or_default();
            let lower = prefab.to_ascii_lowercase();
            let follows = registrar.filter(|_| lower.starts_with(BIOME_PROPS));
            let follows = follows.map(|move_by| move_by.of(position, spawn_yaw(spawn)));
            let (position, yaw) = match follows {
                Some((to, yaw)) if covers(to[0].floor() as i32, to[2].floor() as i32) => (to, yaw),
                _ => (position, None),
            };
            let marker = free.iter_mut().find(|marker| {
                marker.is_some_and(|marker| marker.path.eq_ignore_ascii_case(&prefab))
            });
            if let Some(marker) = marker.and_then(Option::take) {
                let at = crate::protocol::placed_object_position(marker.cell.to_array());
                let yaw = crate::protocol::placed_object_yaw(marker.rotation);
                if let Some(moved) = spawn_moved(spawn, at, Some(yaw)) {
                    part.part = moved;
                    placement.on_markers += 1;
                    continue;
                }
            }
            let cell = position.map(|v| v.floor() as i32);
            if !covers(cell[0], cell[2]) {
                continue;
            }
            let floor = (!PLAZA_DECOR.iter().any(|decor| lower.starts_with(decor)))
                .then(|| {
                    (0..=FLOOR_REACH).find_map(|reach| {
                        ring(cell[0], cell[2], reach).find_map(|(x, z)| {
                            let heights = [ground + 1, ground + 2];
                            heights.into_iter().map(|y| [x, y, z]).find(|at| {
                                covers(at[0], at[2]) && !taken.contains(at) && stands(*at)
                            })
                        })
                    })
                })
                .flatten();
            let moved = floor.and_then(|at| {
                let position = [at[0] as f32 + 0.5, at[1] as f32, at[2] as f32 + 0.5];
                Some((at, spawn_moved(spawn, position, yaw)?))
            });
            match moved {
                Some((at, moved)) => {
                    taken.insert(at);
                    part.part = moved;
                    placement.on_floor += 1;
                }
                None => {
                    gone.insert(index);
                    placement.left_out += 1;
                }
            }
        }
        for phase in &mut entry.script {
            phase.retain(|slot| !matches!(slot, Slot::Spawn(at) if gone.contains(at)));
        }
        for marker in free.into_iter().flatten() {
            if known(&marker.path) {
                placement.objects.push(marker.clone());
            } else {
                placement.unknown_markers += 1;
            }
        }
        // A height under the world's is the top of its block column (OBSERVED: the hub's rule
        // holds (63, -1, 64), and trvd puts a joining player on that column's top block).
        placement.spawn = entry.respawn_point();
        placement.spawn_stands = placement.spawn.is_some_and(|at| {
            let [x, y, z] = at.map(|v| v.floor() as i32);
            if y >= 0 {
                return stands([x, y, z]);
            }
            (1..libretrv_world::COLUMN_HEIGHT).any(|y| stands([x, y, z]))
        });
        (entry, placement)
    }

    /// This entry with a form-A spawn ([`crate::protocol::object_spawn`]: the prefab, a transform
    /// over it and, for a row with `like`, its captured sibling's state, `Self::sibling_state`)
    /// of each of `npcs` whose prefab its spawn burst lacks, standing where `stand` puts its row's
    /// place and on the block it gives (the served floor, `crate::world::columns::npc_stand`;
    /// `as_placed` without one), each under a fresh
    /// entity id above every id the file names and sent after the burst's last spawn, followed
    /// by its sibling's activation made its own (`Self::sibling_activation`); how many it
    /// added. The golden thread's hub NPCs (`libretrv_world::golden_thread::HubNpc`), which the
    /// client shows while their requirements pass: a hub capture holds those in view at its entry
    /// (OBSERVED, the October hub lacks Qubesly 04). An entry that holds none of them is no
    /// official hub's (a synthetic one, a custom one) and is left as it is.
    #[must_use]
    pub fn with_npcs(
        &self,
        npcs: &[libretrv_world::golden_thread::HubNpc],
        stand: impl Fn([f32; 3]) -> ([f32; 3], [i32; 3]),
    ) -> (Self, usize) {
        let held: HashSet<String> = (self.spawn_burst.iter())
            .filter_map(|part| spawn_prefab(&part.part))
            .map(|prefab| prefab.to_ascii_lowercase())
            .collect();
        let lacks = |npc: &libretrv_world::golden_thread::HubNpc| {
            !held.contains(&npc.prefab.to_ascii_lowercase())
        };
        if npcs.iter().all(lacks) {
            return (self.clone(), 0);
        }
        let mut entry = self.clone();
        let phase = (0..entry.script.len())
            .rev()
            .find(|&phase| {
                entry.script[phase]
                    .iter()
                    .any(|slot| matches!(slot, Slot::Spawn(_)))
            })
            .unwrap_or(WORLD_DATA);
        let last = entry.script[phase]
            .iter()
            .rposition(|slot| matches!(slot, Slot::Spawn(_)));
        let mut at = last.map_or(entry.script[phase].len(), |last| last + 1);
        let mut added = 0;
        for npc in npcs.iter().filter(|npc| lacks(npc)) {
            let id = entry.highest_entity_id + 1;
            let (stood, floor) = stand(npc.at);
            let place = crate::protocol::transform_component(stood, None, Some(npc.yaw));
            let like = (npc.like.iter()).find(|like| held.contains(&like.to_ascii_lowercase()));
            let state = like.and_then(|like| {
                let state = self.sibling_state(like, &npc.prefab, &place, (floor, npc.yaw));
                if state.is_none() {
                    warn!(
                        prefab = npc.prefab,
                        like, "a hub NPC's sibling does not read; its prefab alone"
                    );
                }
                state
            });
            let activation = state
                .as_ref()
                .and(like)
                .and_then(|like| self.sibling_activation(like, &npc.prefab, id));
            let overrides = state.unwrap_or(place);
            let message = crate::protocol::object_spawn(id, &npc.prefab, overrides, stood);
            let Ok(spawn) = wire::WorldSpawnEntity::from_raw(&message) else {
                error!(
                    prefab = npc.prefab,
                    "a hub NPC's spawn does not read back; left out"
                );
                continue;
            };
            entry.highest_entity_id = id;
            entry.entities.insert(id);
            entry.spawn_burst.push(Part {
                part: spawn,
                subst: Vec::new(),
            });
            entry.script[phase].insert(at, Slot::Spawn(entry.spawn_burst.len() - 1));
            at += 1;
            if let Some(message) = activation {
                let subst = Vec::new();
                entry.captured.push(Captured { message, subst });
                entry.script[phase].insert(at, Slot::Captured(entry.captured.len() - 1));
                at += 1;
            }
            added += 1;
        }
        entry.summary.spawns = entry.spawn_burst.len();
        (entry, added)
    }

    /// The override list of a hub NPC of `prefab` spawned as its captured sibling `like` (form A):
    /// every component of the sibling's spawn in its order, the rest byte for byte but what is the
    /// NPC's own: its core (0x0) with `prefab` for its path, its transform from `place` (an
    /// override list holding it), its brain's home cell (0x56 f15, the block it stands on) and
    /// facing (f26) from `home`,
    /// its state machine (0x302) with its own name in its dialogue keys, and its interaction
    /// requirements (0x1DE) and quest marker (0x7EE), left to its prefab. OBSERVED, the official
    /// server's Qubesly 04 against its Qubesly 03 in the hub (session 20261205T162956Z conn 2,
    /// both 34 components in form B): these differ and no other does, the bounds size (0x2A) aside
    /// by 1e-6. Its per-player flags (0x316) are the sibling's, which the entry holds cleared of
    /// the capture's players ([`HubEntry::without_stale_flags`]) and the world host writes for its
    /// own. `None` when the entry holds no spawn of `like`, it holds a substitution inside its
    /// components, or its core does not begin with its path.
    fn sibling_state(
        &self,
        like: &str,
        prefab: &str,
        place: &[u8],
        home: ([i32; 3], f32),
    ) -> Option<Vec<u8>> {
        let part = (self.spawn_burst.iter()).find(|part| {
            spawn_prefab(&part.part).is_some_and(|path| path.eq_ignore_ascii_case(like))
        })?;
        let inside =
            |subst: &Subst| matches!(subst, Subst::EntityFixed64(..) | Subst::WorldFixed64(..));
        if part.subst.iter().any(inside) {
            return None;
        }
        let form_a = part.part.asset_path.is_some();
        let leaf = |path: &str| path.rsplit('/').next().unwrap_or(path).to_owned();
        let (from, to) = (leaf(like), leaf(prefab));
        let components = spawn_components(&part.part);
        let place = UpdateView::parse_lenient(place).ok()?;
        let place = place.components().first()?;
        let placed = components.iter().any(|view| view.wire() == place.wire());
        let mut run = libretrv_entity::UpdateBuilder::new();
        for view in &components {
            if view.wire() == 0 {
                run.push_raw(0, with_path(view.body(), like, prefab)?);
                if !placed {
                    run.push_raw(place.wire(), place.body().to_vec());
                }
                continue;
            }
            let body = match view.wire() {
                wire if wire == place.wire() => Some(place.body().to_vec()),
                INTERACTION_REQUIREMENT_COMPONENT | QUEST_MARKER => None,
                wires::AI => brain_home(view, form_a, home),
                BRAIN_STATES => renamed(view.body(), from.as_bytes(), to.as_bytes()),
                _ => Some(view.body().to_vec()),
            };
            if let Some(body) = body {
                run.push_raw(view.wire(), body);
            }
        }
        Some(run.bytes())
    }

    /// The update that made `like`'s spawn active, made the NPC `prefab`'s as entity `id`: the
    /// first update of `like` the entry sends holding its locomotion (0x58), as captured, but for
    /// a transform and per-player flags (0x316), which it leaves out (the NPC's spawn holds its own
    /// place, the world host writes the flags), and with the NPC's own name in its state machine's
    /// keys (0x302). OBSERVED: the official server sent each hub NPC one in its spawn's frame
    /// (0x58, 0x26 and 0x302; Qubesly 04 and 03 in session 20261205T162956Z conn 2, and 01, 02
    /// and 05). `None` when the entry sends none, or one with a substitution but its entity id.
    fn sibling_activation(&self, like: &str, prefab: &str, id: u64) -> Option<RawMessage> {
        let sibling = (self.spawn_burst.iter())
            .find(|part| {
                spawn_prefab(&part.part).is_some_and(|path| path.eq_ignore_ascii_case(like))
            })?
            .part
            .entity_id?;
        let update = (self.script.iter().flatten()).find_map(|slot| {
            let Slot::Captured(at) = *slot else {
                return None;
            };
            let captured = self.captured.get(at)?;
            let message = &captured.message;
            // Its entity id (f0) aside, which the copy writes as the NPC's.
            let fixed = (captured.subst.iter()).all(|subst| matches!(subst, Subst::Entity(0)));
            let ours = message.type_id == wire::WorldEntityUpdate::TYPE_ID
                && fixed
                && message.field(0)?.value.as_int()? == i128::from(sibling);
            let run = message.field(1)?.value.as_bytes().filter(|_| ours)?;
            let view = UpdateView::parse_lenient(run).ok()?;
            let active = view
                .components()
                .iter()
                .any(|c| c.wire() == wires::LOCOMOTION);
            active.then_some(view)
        })?;
        let leaf = |path: &str| path.rsplit('/').next().unwrap_or(path).to_owned();
        let (from, to) = (leaf(like), leaf(prefab));
        let mut run = libretrv_entity::UpdateBuilder::new();
        for view in update.components() {
            let body = match view.wire() {
                wires::TRANSFORM | VISIBILITY_FLAG_COMPONENT => continue,
                BRAIN_STATES => renamed(view.body(), from.as_bytes(), to.as_bytes())?,
                _ => view.body().to_vec(),
            };
            run.push_raw(view.wire(), body);
        }
        Some(crate::protocol::entity_update(id, &[run.bytes()]))
    }

    /// This entry with each form-A spawn of `prefab` holding no interaction requirement (0x1DE
    /// with no conditions, over its prefab's), which the client tests on its own before it shows
    /// the NPC, so that the world host's per-player flags (0x316) alone say who sees it: a
    /// stand-in's (data/golden_thread.yaml `stand_ins`); and how many it opened. A spawn in form
    /// B, or with a substitution inside its components, is left as it is.
    #[must_use]
    pub fn with_requirements_open(&self, prefab: &str) -> (Self, usize) {
        let mut open = libretrv_entity::Body::new(INTERACTION_REQUIREMENT_COMPONENT)
            .expect("0x1DE is in the schema");
        (open.set(0, Val::List(Vec::new())))
            .and_then(|open| open.set(1, Val::List(Vec::new())))
            .expect("0x1DE's conditions are object arrays");
        let open = open.encode();
        let mut entry = self.clone();
        let mut opened = 0;
        let inside =
            |subst: &Subst| matches!(subst, Subst::EntityFixed64(..) | Subst::WorldFixed64(..));
        for part in &mut entry.spawn_burst {
            let ours =
                spawn_prefab(&part.part).is_some_and(|path| path.eq_ignore_ascii_case(prefab));
            if !ours || part.part.asset_path.is_none() || part.subst.iter().any(inside) {
                continue;
            }
            // A form-A spawn's entity is its components' run, no header (`spawn_components`).
            let Ok(view) = UpdateView::parse(&part.part.entity) else {
                continue;
            };
            let rebuilt = |open: Option<&[u8]>| {
                let mut builder = libretrv_entity::UpdateBuilder::new();
                let mut held = false;
                for component in view.components() {
                    let wire = component.wire();
                    let body = match open {
                        Some(open) if wire == INTERACTION_REQUIREMENT_COMPONENT => {
                            held = true;
                            open.to_vec()
                        }
                        _ => component.body().to_vec(),
                    };
                    builder.push_raw(wire, body);
                }
                if let Some(open) = open.filter(|_| !held) {
                    builder.push_raw(INTERACTION_REQUIREMENT_COMPONENT, open.to_vec());
                }
                builder.bytes()
            };
            // An entity whose framing trvd would not write back as it came is left as it is.
            if rebuilt(None) != part.part.entity.as_ref() {
                continue;
            }
            part.part.entity = rebuilt(Some(&open)).into();
            opened += 1;
        }
        (entry, opened)
    }

    /// This entry with `spawn` sent after every part before `WORLD_READY` (a cave's Pell,
    /// `crate::world::host::geode::entry`); itself, with an error, for a spawn that does not read
    /// back.
    #[must_use]
    pub fn with_first_spawn(&self, spawn: &RawMessage) -> Self {
        let Ok(spawn) = wire::WorldSpawnEntity::from_raw(spawn) else {
            error!("an entry spawn does not read back; left out");
            return self.clone();
        };
        let mut entry = self.clone();
        if let Some(id) = spawn.entity_id {
            entry.entities.insert(id);
        }
        entry.spawn_burst.push(Part {
            part: spawn,
            subst: Vec::new(),
        });
        let at = Slot::Spawn(entry.spawn_burst.len() - 1);
        entry.script[WORLD_DATA].push(at);
        entry.summary.spawns = entry.spawn_burst.len();
        entry
    }

    /// The entry without the entities of its spawn burst `drop` takes, and how many it left out.
    fn without_spawns_where(
        &self,
        drop: impl Fn(&wire::WorldSpawnEntity) -> bool,
    ) -> (Self, usize) {
        let mut entry = self.clone();
        let mut left_out = 0;
        for phase in &mut entry.script {
            phase.retain(|slot| {
                let Slot::Spawn(at) = slot else {
                    return true;
                };
                let kept = (self.spawn_burst.get(*at)).is_none_or(|part| !drop(&part.part));
                left_out += usize::from(!kept);
                kept
            });
        }
        (entry, left_out)
    }

    /// The entry of an adventure world made from this hub entry (module docs, "An adventure
    /// world's entry"): `descriptor`, the world's `WORLD_DATA`, with the hub's empty
    /// `WORLD_ZONE_STATE` after it; map data of the column manifest of `columns` and a stub
    /// `WORLD_MAP_DATA {0: x, 1: z}` of each, which the world host fills from the world's model
    /// (`crate::world::host::WorldHost::entry_map_data`); and after `WORLD_READY` the hub's
    /// notices, permission state, the player's own privilege level, the services less
    /// [`HUB_ONLY_SERVICES`] and the own line, in the hub's order. The players are this entry's.
    #[must_use]
    pub fn adventure(&self, descriptor: wire::WorldData, columns: &[[i32; 2]]) -> Self {
        self.adventure_with_dungeons(descriptor, columns, None, None)
    }

    /// [`HubEntry::adventure`], with `dungeon_map`, a `worldmapdungeon` body
    /// ([`super::dungeon_map_body`]), in place of the one the services hold, when given; and
    /// with the hub's `invasion` service kept as the world's, `invasion`'s kind in its path
    /// (`invasion_standard`, OBSERVED aw; the Everdark's `invasion_shadow`) and its 0x18A
    /// (`crate::protocol::invasion_body`), when given.
    #[must_use]
    pub fn adventure_with_dungeons(
        &self,
        descriptor: wire::WorldData,
        columns: &[[i32; 2]],
        dungeon_map: Option<&[u8]>,
        invasion: Option<(&str, &[u8])>,
    ) -> Self {
        let mut captured = Vec::new();
        let mut script: [Vec<Slot>; 3] = Default::default();
        let mut keep = |message: RawMessage, subst: Vec<Subst>, phase: &mut Vec<Slot>| {
            captured.push(Captured { message, subst });
            phase.push(Slot::Captured(captured.len() - 1));
        };
        let pairs: Vec<(i32, i32)> = columns.iter().map(|&[x, z]| (x, z)).collect();
        keep(
            crate::protocol::column_manifest(&pairs),
            Vec::new(),
            &mut script[MAP_DATA],
        );
        for &[x, z] in columns {
            keep(
                crate::world::columns::map_stub(x, z),
                Vec::new(),
                &mut script[MAP_DATA],
            );
        }
        script[WORLD_DATA].push(Slot::Descriptor);
        for slot in &self.script[WORLD_DATA] {
            if let Slot::Captured(at) = *slot
                && let Some(zone_state) = self.captured.get(at)
                && zone_state.message.type_id == wire::WorldZoneState::TYPE_ID
            {
                keep(
                    zone_state.message.clone(),
                    zone_state.subst.clone(),
                    &mut script[WORLD_DATA],
                );
            }
        }
        let mut services = Vec::new();
        let mut mapped = false;
        let fishing_body = adventure_fishing_body();
        for slot in &self.script[PLAYER_LOADED] {
            match *slot {
                Slot::Notice(_) | Slot::Permission | Slot::Own => {
                    script[PLAYER_LOADED].push(*slot);
                }
                Slot::Service(at) => {
                    let Some(service) = self.services.get(at) else {
                        continue;
                    };
                    let name = service.part.name.as_deref();
                    let invaded = invasion
                        .filter(|_| name == Some("invasion"))
                        .and_then(|(kind, body)| invaded(service, kind, body));
                    if let Some(invaded) = invaded {
                        services.push(invaded);
                        script[PLAYER_LOADED].push(Slot::Service(services.len() - 1));
                        continue;
                    }
                    let hub_only = name.is_some_and(|name| HUB_ONLY_SERVICES.contains(&name));
                    if !hub_only {
                        let ours = dungeon_map
                            .and_then(|body| with_component(service, super::DUNGEON_MAP, body));
                        mapped |= ours.is_some();
                        let service = ours.unwrap_or_else(|| service.clone());
                        let fishing = with_component(&service, FISHING_SERVICE, &fishing_body);
                        let service = fishing.unwrap_or(service);
                        services.push(service);
                        script[PLAYER_LOADED].push(Slot::Service(services.len() - 1));
                    }
                }
                Slot::Captured(at) => {
                    if let Some(event) = self.captured.get(at)
                        && self.is_own_event(&event.message)
                    {
                        keep(
                            event.message.clone(),
                            event.subst.clone(),
                            &mut script[PLAYER_LOADED],
                        );
                    }
                }
                Slot::Spawn(_) | Slot::Descriptor => {}
            }
        }
        if dungeon_map.is_some() && !mapped {
            warn!("no service of the entry holds worldmapdungeon; the world map lists no dungeon");
        }
        let summary = HubEntrySummary {
            descriptor: true,
            atlas: self.summary.atlas,
            services: services.len(),
            notices: self.notices.len(),
            permission: self.permission.is_some(),
            spawns: 0,
            plots: 0,
            captured: captured.len(),
            untyped: 0,
        };
        // The hub found its Daily Bonus (and warned if it could not), so look only then.
        let daily_bonus = self
            .daily_bonus
            .as_ref()
            .and_then(|_| daily_bonus_days(&services));
        let contests = self
            .contests
            .and_then(|_| service_taking(&services, CONTESTS));
        let challenge = self
            .challenge
            .and_then(|_| service_taking(&services, CHALLENGE));
        let permissions = self
            .permissions
            .and_then(|_| service_taking(&services, PERMISSIONS));
        let schedule = self
            .schedule
            .and_then(|_| service_taking(&services, SCHEDULE));
        Self {
            descriptor: Some(Part {
                part: descriptor,
                subst: Vec::new(),
            }),
            services,
            notices: self.notices.clone(),
            permission: self.permission.clone(),
            spawn_burst: Vec::new(),
            plots: Vec::new(),
            captured,
            own: self.own.clone(),
            script,
            captured_own: self.captured_own,
            entities: self.entities.clone(),
            highest_entity_id: self.highest_entity_id,
            players: Arc::clone(&self.players),
            starter: self.starter,
            new_start: self.new_start.clone(),
            daily_bonus,
            contests,
            challenge,
            permissions,
            schedule,
            summary,
        }
    }

    /// The entry with its respawn service made the one `kind` names, as the Sky Realm's is
    /// (OBSERVED: its `respawn_controller` the hub's but for the path's last part,
    /// `respawn_releasable`, and the rule's body, `{0: 0, 3: (0, 0, 0)}`): the service's path ends
    /// in `kind` where the hub's ends in `respawn_hub`, and its rule is `rule` (f0) at the origin.
    /// A service that does not hold the hub's path or rule stays as captured, with an error.
    #[must_use]
    pub fn with_respawn(self, kind: &str, rule: i64) -> Self {
        let mut body = libretrv_entity::Body::new(RESPAWN_RULE).expect("in the schema");
        body.set(0, Val::Int(rule))
            .and_then(|body| body.set(3, Val::Floats(vec![0.0; 3])))
            .expect("the rule's fields");
        self.with_respawn_rule(kind, RESPAWN_RULE, &body.encode())
    }

    /// The entry with `body` in place of the component `wire` of the service `name`, the rest
    /// as captured (a delve's empty portalservice, D4).
    #[must_use]
    pub fn with_service_component(mut self, name: &str, wire: u64, body: &[u8]) -> Self {
        for service in &mut self.services {
            if service.part.name.as_deref() == Some(name)
                && let Some(swapped) = with_component(service, wire, body)
            {
                *service = swapped;
            }
        }
        self
    }

    /// The entry with its respawn service made the one `kind` names, its rule the component
    /// `wire` of `body` in the place of the hub's ([`HubEntry::with_respawn`]; a coin game's rule
    /// is another component, OBSERVED).
    #[must_use]
    pub fn with_respawn_rule(mut self, kind: &str, wire: u64, body: &[u8]) -> Self {
        for service in &mut self.services {
            if service.part.name.as_deref() != Some(RESPAWN_SERVICE) {
                continue;
            }
            let own = (libretrv_entity::EntityView::parse(&service.part.entity).ok())
                .and_then(|view| Some(view.component(0)?.body().to_vec()))
                .and_then(|own| renamed_path(&own, HUB_RESPAWN, kind));
            let swapped = own
                .and_then(|own| with_component(service, 0, &own))
                .and_then(|swapped| with_component_as(&swapped, RESPAWN_RULE, wire, body));
            match swapped {
                Some(swapped) => *service = swapped,
                None => error!(
                    service = service.part.id,
                    "the entry's respawn service is not the hub's form; it stays the hub's"
                ),
            }
        }
        self
    }

    /// The entry with the service `name`, whose entity `entity` makes under the id it is given,
    /// after its last service: the first id above its services' that none of its entities holds
    /// (OBSERVED: an adventure world's own services follow the hub's, aw's `crystal_gear_generator`
    /// 45 after 44). Left out, with an error, when that id is above every id the entry names,
    /// where trvd's counter hands out its own.
    #[must_use]
    pub fn with_own_service(mut self, name: &str, entity: impl FnOnce(u64) -> Vec<u8>) -> Self {
        let spawns = self
            .spawn_burst
            .iter()
            .filter_map(|part| part.part.entity_id);
        let held: HashSet<u64> = (self.services().map(|service| service.id))
            .chain(spawns)
            .chain(self.entities.iter().copied())
            .chain([self.captured_own])
            .collect();
        let mut id = self.services().map(|service| service.id).max().unwrap_or(0) + 1;
        while held.contains(&id) {
            id += 1;
        }
        if id > self.highest_entity_id {
            error!(
                service = name,
                "no entity id is free below trvd's own; the service is left out"
            );
            return self;
        }
        let service = ServiceEntity {
            id,
            name: Some(name.to_owned()),
            entity: Bytes::from(entity(id)),
        };
        self.services.push(Part {
            part: service,
            subst: Vec::new(),
        });
        self.entities.insert(id);
        let loaded = &mut self.script[PLAYER_LOADED];
        let last = loaded
            .iter()
            .rposition(|slot| matches!(slot, Slot::Service(_)));
        let at = last.map_or(loaded.len(), |last| last + 1);
        loaded.insert(at, Slot::Service(self.services.len() - 1));
        self.summary.services = self.services.len();
        self
    }

    /// The entry with `body` in place of the component `wire` of the service that holds it, as
    /// captured otherwise; with an error and as it was when no service holds it in the hub's form.
    #[must_use]
    pub fn with_service_body(mut self, wire: u64, body: &[u8]) -> Self {
        let holds = |service: &Part<ServiceEntity>| {
            let view = libretrv_entity::EntityView::parse(&service.part.entity).ok();
            view.is_some_and(|view| view.component(wire).is_some())
        };
        let Some(at) = self.services.iter().position(holds) else {
            error!(
                wire = format_args!("{wire:#x}"),
                "the entry holds no such service"
            );
            return self;
        };
        if let Some(swapped) = with_component(&self.services[at], wire, body) {
            self.services[at] = swapped;
        }
        self
    }

    /// The entry with its services in the entry frame in `order`, by name (`None` the unnamed
    /// ones), any other after them in the order they had; the other slots stay where they were.
    #[must_use]
    pub fn with_service_order(mut self, order: &[Option<String>]) -> Self {
        let loaded = &mut self.script[PLAYER_LOADED];
        let at: Vec<usize> = (loaded.iter().enumerate())
            .filter(|(_, slot)| matches!(slot, Slot::Service(_)))
            .map(|(at, _)| at)
            .collect();
        let mut slots: Vec<Slot> = at.iter().map(|&at| loaded[at]).collect();
        let services = &self.services;
        let rank = |slot: &Slot| {
            let Slot::Service(service) = *slot else {
                return order.len();
            };
            let name = services.get(service).map(|s| s.part.name.as_deref());
            (order.iter())
                .position(|own| Some(own.as_deref()) == name)
                .unwrap_or(order.len())
        };
        slots.sort_by_key(rank);
        for (at, slot) in at.into_iter().zip(slots) {
            loaded[at] = slot;
        }
        self
    }

    /// Whether `message` is a net event of [`OWN_EVENTS`] about the captured player's own entity.
    fn is_own_event(&self, message: &RawMessage) -> bool {
        message.type_id == wire::WorldNetEvent::TYPE_ID
            && wire::WorldNetEvent::from_raw(message).is_ok_and(|event| {
                event.entity_id == self.captured_own
                    && OWN_EVENTS.contains(&event.event_name.as_str())
            })
    }

    /// Where the entry's respawn rule puts a player: f3 of its respawn service's rule (0x18E),
    /// when it holds a finite one (OBSERVED: the hub's holds the hub's spawn; INFERRED
    /// the same of another hub's).
    #[must_use]
    pub fn respawn_point(&self) -> Option<[f32; 3]> {
        let service = (self.services()).find(|s| s.name.as_deref() == Some(RESPAWN_SERVICE))?;
        let view = libretrv_entity::EntityView::parse(&service.entity).ok()?;
        match view.component(RESPAWN_RULE)?.field(3)? {
            Val::Floats(at) if at.len() == 3 && at.iter().all(|v| v.is_finite()) => {
                Some([at[0], at[1], at[2]])
            }
            _ => None,
        }
    }

    /// The world's descriptor, the entry's `WORLD_DATA` as the capture holds it, when it reads
    /// as its struct.
    #[must_use]
    pub fn descriptor(&self) -> Option<&wire::WorldData> {
        self.descriptor.as_ref().map(|part| &part.part)
    }

    /// The id of the first service entity whose entity holds the component `wire`
    /// (`worldmapdungeon`'s for a world change of its dungeons' marks).
    #[must_use]
    pub fn service_holding(&self, wire: u64) -> Option<u64> {
        self.services().find_map(|service| {
            libretrv_entity::EntityView::parse(&service.entity)
                .ok()?
                .component(wire)
                .map(|_| service.id)
        })
    }

    /// The body of the component `wire` the first service holding one carries, as captured (the
    /// `scheduledeventservice`'s 0x2FA, which [`super::EventSchedule`] brings up to now).
    #[must_use]
    pub fn service_component(&self, wire: u64) -> Option<Vec<u8>> {
        self.services().find_map(|service| {
            let view = libretrv_entity::EntityView::parse(&service.entity).ok()?;
            Some(view.component(wire)?.body().to_vec())
        })
    }

    /// The world services, in the order sent, as the capture holds them.
    pub fn services(&self) -> impl Iterator<Item = &ServiceEntity> {
        self.services.iter().map(|part| &part.part)
    }

    /// The item carry limits the entry's `ItemRestrictionService` holds, which its client reads
    /// too: each `ItemLimit` row of its 0x3C2, `{0: limit, 1: item path, 2: the most its
    /// expansions add}` (`libretrv_world::item_limits`); none without one.
    #[must_use]
    pub fn item_limits(&self) -> ItemLimits {
        let rows = self.services().find_map(|service| {
            let view = EntityView::parse_lenient(&service.entity).ok()?;
            let data = view.component(ITEM_RESTRICTIONS)?.get(0, 0);
            let Some(Val::Obj(data)) = data else {
                return None;
            };
            let Some(Val::List(rows)) = data.get(0, 0).cloned() else {
                return None;
            };
            let row = |row: Val| match row {
                Val::Obj(row) => match (row.get(0, 1), row.get(0, 0)) {
                    (Some(Val::Str(path)), Some(Val::Int(limit))) => {
                        let most = match row.get(0, 2) {
                            Some(Val::Int(most)) => *most,
                            _ => 0,
                        };
                        Some((path.clone(), *limit, most))
                    }
                    _ => None,
                },
                _ => None,
            };
            Some(rows.into_iter().filter_map(row).collect::<Vec<_>>())
        });
        ItemLimits::new(rows.unwrap_or_default())
    }

    /// The notices, in the order sent.
    #[must_use]
    pub fn notices(&self) -> &[wire::WorldLocalizedNotice] {
        &self.notices
    }

    /// The permission state as the capture holds it, when it reads as its struct.
    #[must_use]
    pub fn permission(&self) -> Option<&wire::WorldPermissionState> {
        self.permission.as_ref().map(|part| &part.part)
    }

    /// The spawn burst, in the order sent, as the capture holds it.
    pub fn spawn_burst(&self) -> impl Iterator<Item = &wire::WorldSpawnEntity> {
        self.spawn_burst.iter().map(|part| &part.part)
    }

    /// The spawns of the burst the entry sends, in the order sent.
    pub fn spawns_sent(&self) -> impl Iterator<Item = &wire::WorldSpawnEntity> {
        let slots = self.script.iter().flatten();
        let spawns = slots.filter_map(|slot| match slot {
            Slot::Spawn(at) => self.spawn_burst.get(*at),
            _ => None,
        });
        spawns.map(|part| &part.part)
    }

    /// The entry without the per-player flags (0x316 f0) its spawns' capture holds: those of the
    /// capture's players, none of whom is a player of trvd's (trvd's ids start above every id the
    /// file names), which the world host writes for its own players instead
    /// (`crate::world::host`'s visibility); and how many spawns it cleared. A spawn that cannot be
    /// rebuilt keeps them.
    #[must_use]
    pub fn without_stale_flags(&self) -> (Self, usize) {
        let mut entry = self.clone();
        let mut cleared = 0;
        for part in &mut entry.spawn_burst {
            if let Some(ours) = without_flags(part) {
                *part = ours;
                cleared += 1;
            }
        }
        (entry, cleared)
    }

    /// The plots of the spawn burst, which trvd spawns itself; the entry sends none of their
    /// spawns. With [`HubEntry::with_plots`], those past it too.
    #[must_use]
    pub fn plots(&self) -> &[CapturedPlot] {
        &self.plots
    }

    /// This entry with the captured plots `plots` past its spawn burst (`world.map_columns`,
    /// [`crate::CapturedColumns::plots`]) whose lots its own plots lack, and how many it took.
    #[must_use]
    pub fn with_plots(&self, plots: &[CapturedPlot]) -> (Self, usize) {
        let mut entry = self.clone();
        for plot in plots {
            if self
                .plots
                .iter()
                .all(|own| own.spec.origin != plot.spec.origin)
            {
                entry.plots.push(plot.clone());
            }
        }
        let taken = entry.plots.len() - self.plots.len();
        (entry, taken)
    }

    /// The highest entity id at a place the file names. trvd numbers its players, and every
    /// entity it gives an id, above it, so that nothing shares an id with an entity of the entry.
    #[must_use]
    pub fn highest_entity_id(&self) -> u64 {
        self.highest_entity_id
    }

    /// The map columns the map data sends, as their `WORLD_MAP_DATA` messages in the order sent;
    /// empty when it sends none. Columns carry no per-player values, so these are the messages
    /// every entry gets. The hub's model of its map is made of them, and map streaming starts from
    /// them ([`crate::world::columns`]).
    #[must_use]
    pub fn map_columns(&self) -> Vec<RawMessage> {
        self.script[MAP_DATA]
            .iter()
            .filter_map(|slot| match slot {
                Slot::Captured(at) => self.captured.get(*at),
                _ => None,
            })
            .filter(|captured| captured.subst.is_empty())
            .map(|captured| &captured.message)
            .filter(|m| m.type_id == wire::WorldMapData::TYPE_ID && m.field(2).is_some())
            .cloned()
            .collect()
    }

    /// The origins the map data sends without a column, in the order sent: the stubs startup adds
    /// for columns the entry's column manifest lists and no source holds, with generated ground
    /// (`crate::world::columns::map_stub`), which the hub's model generates.
    #[must_use]
    pub fn map_stubs(&self) -> Vec<[i32; 2]> {
        self.script[MAP_DATA]
            .iter()
            .filter_map(|slot| match slot {
                Slot::Captured(at) => self.captured.get(*at),
                _ => None,
            })
            .filter(|captured| captured.subst.is_empty())
            .filter_map(|captured| crate::world::columns::stub_origin(&captured.message))
            .collect()
    }

    /// The builder of the players.
    #[must_use]
    pub fn players(&self) -> &PlayerBuilder {
        &self.players
    }

    /// The starter class's wire number ([`crate::world::classes`]), when classes are owned: a new
    /// player owns only this one ([`libretrv_world::RegistryOptions::starter_class`]). `None`, as in
    /// trvd's tests: every class is available.
    #[must_use]
    pub fn starter_class(&self) -> Option<i64> {
        self.starter
    }

    /// The health every player has in full: the maximum of the players' base stats (OBSERVED: the
    /// official regeneration stops at the entry's value, docs/research/s8-mob-attacks.md
    /// section 5).
    #[must_use]
    pub fn player_health(&self) -> f64 {
        f64::from(self.players.stats().max_health())
    }

    /// The ability bar of a player in class `class` at the start level whose own entity got
    /// `ids`, without gem swaps ([`HubEntry::ability_bar_at`]).
    #[must_use]
    pub fn ability_bar(&self, class: i64, ids: &OwnIds) -> Vec<(String, u64)> {
        self.ability_bar_at(class, START_LEVEL_U64, ids)
    }

    /// The ability bar of a player in class `class` at `level` whose own entity got `ids`, without
    /// gem swaps ([`HubEntry::usable_bar_at`] has them): each ability's prefab path and the id its
    /// entity gives it ([`PlayerBuilder::bar`]).
    #[must_use]
    pub fn ability_bar_at(&self, class: i64, level: u64, ids: &OwnIds) -> Vec<(String, u64)> {
        self.players.bar_at(class, level, ids)
    }

    /// [`HubEntry::ability_bar_at`] with `swaps` in place, with `tiers` its tier items and the
    /// collectables `choices` chose, without its locked items ([`PlayerBuilder::usable_bar_at`]).
    #[must_use]
    pub fn usable_bar_at(
        &self,
        class: i64,
        level: u64,
        choices: Option<&PlayerProfile>,
        swaps: &BTreeMap<String, Equippable>,
        tiers: bool,
        ids: &OwnIds,
    ) -> Vec<(String, u64)> {
        (self.players).usable_bar_at(class, level, choices, swaps, tiers, ids)
    }

    /// The items a switch to class `class` at `level`, with `swaps` and `tiers`, starts the
    /// cooldowns of ([`PlayerBuilder::switch_slots`]).
    #[must_use]
    pub fn switch_slots(
        &self,
        class: i64,
        level: u64,
        swaps: &BTreeMap<String, Equippable>,
        tiers: bool,
    ) -> Vec<String> {
        self.players.switch_slots(class, level, swaps, tiers)
    }

    /// How many fresh entity ids each entry's own entity needs besides the player's: the
    /// abilities, chosen collectables and a ridden conveyance's launcher its ability bar embeds
    /// ([`PlayerBuilder::max_embedded`]).
    /// trvd hands them out from its entity counter ([`EntryContext::embedded_ids`]); the items
    /// a player holds have libretrv-world's ids.
    #[must_use]
    pub fn embedded_entities(&self) -> usize {
        self.players.max_embedded()
    }

    /// Sent on the map-data connection after `WORLD_POST_LOGIN_ACK_ACK`, once the world
    /// connection has sent [`HubEntry::world_data_messages`] (and
    /// [`crate::protocol::MAP_DATA_AFTER_WORLD_DATA`] later), the order of S1: the map data's
    /// messages, which end with an empty `WORLD_MAP_DATA` when they hold none, since that is what
    /// makes the client send `WORLD_READY` (P1). One message per frame.
    #[must_use]
    pub fn map_data_messages(&self, entry: &EntryContext) -> Vec<RawMessage> {
        let mut messages = self.render(MAP_DATA, entry, None);
        if !messages
            .iter()
            .any(|m| m.type_id == wire::WorldMapData::TYPE_ID)
        {
            messages.push(RawMessage::empty(wire::WorldMapData::TYPE_ID));
        }
        messages
    }

    /// Sent on the world connection once the client joined the channel (`WORLD_CHANNEL_JOIN`),
    /// or at `WORLD_READY` if no join came first: `WORLD_DATA` (P1 needs it before
    /// `WORLD_LOCAL_PLAYER_LOADED`), its clock f9 the context's [`EntryContext::world_time`], and
    /// what the entry sends with it, the spawn burst among them. One message per frame.
    #[must_use]
    pub fn world_data_messages(&self, entry: &EntryContext) -> Vec<RawMessage> {
        self.render(WORLD_DATA, entry, None)
    }

    /// Sent on the world connection after `WORLD_READY`, before the other players are spawned:
    /// the notices, the permission state, the world's clock ([`crate::protocol::world_clock`],
    /// with [`EntryContext::world_time`]), the services and the own `WORLD_LOCAL_PLAYER_LOADED`,
    /// with the player's own entity built from its profile in field 2 ([`PlayerBuilder::own`]; for
    /// an entry trvd did not fill in, a player without a name in the starter class on the spawn
    /// block), and the context's day ([`EntryContext::weekday`]). One message per frame.
    #[must_use]
    pub fn player_loaded_messages(&self, entry: &EntryContext) -> Vec<RawMessage> {
        let fallback;
        let profile = match &entry.profile {
            Some(profile) => profile,
            None => {
                fallback = self.fallback(entry);
                &fallback
            }
        };
        let own = self
            .players
            .own(profile, &entry.own_ids(), entry.account_id)
            .unwrap_or_else(|build| {
                // The builder's bodies are checked by its tests; this is a bug.
                error!(%build, "the player's own entity could not be built");
                Vec::new()
            });
        let mut messages = self.render(PLAYER_LOADED, entry, Some(&Bytes::from(own)));
        if let Some(time) = entry.world_time {
            // After the notices, the permission state and the own privilege event, before the
            // services (OBSERVED, 10 of 10 entries).
            let first = messages.iter().position(|message| {
                message.type_id == wire::WorldServiceState::TYPE_ID
                    || message.type_id == wire::WorldLocalPlayerLoaded::TYPE_ID
            });
            let clock = crate::protocol::world_clock(entry.wire_world_id, time);
            messages.insert(first.unwrap_or(messages.len()), clock);
        }
        let loaded = messages
            .iter()
            .position(|message| message.type_id == wire::WorldLocalPlayerLoaded::TYPE_ID);
        // None in a tutorial world, so that the Welcome screen first opens in the hub (OBSERVED:
        // 0 of 1 tutorial entries, 7 of the 9 others), nor in the Drowned World (OBSERVED 0 of 2).
        if let (Some(_), Some(at), true) = (entry.weekday, loaded, entry.welcome) {
            let bonus = crate::protocol::login_bonus(entry.entity_id);
            messages.insert(at + 1, bonus);
        }
        // The respawn gate open, right after it (OBSERVED, every entry of the four captures).
        if let Some(at) = loaded {
            let gate = crate::protocol::respawn_gate_open(entry.entity_id);
            messages.insert(at + 1, gate);
        }
        // The notices last, after the gate (OBSERVED, the Drowned World's entry from the hub).
        if entry.notices_last {
            let notice =
                |message: &RawMessage| message.type_id == wire::WorldLocalizedNotice::TYPE_ID;
            let (notices, rest): (Vec<_>, Vec<_>) = messages.into_iter().partition(notice);
            messages = rest;
            messages.extend(notices);
        }
        if profile.privilege != 0 {
            for message in &mut messages {
                if let Some(level) = privilege_level(message, entry.entity_id, profile.privilege) {
                    *message = level;
                }
            }
        }
        messages
    }

    /// The entity the other players get of a player, as `WORLD_PLAYER_FULL_DATA` field 1 carries
    /// it before deflating ([`crate::protocol::player_full_data_of`]): the player `profile`
    /// describes (name, active class, position, facing, current health) as
    /// [`PlayerBuilder::others_entity`] builds it, with `ids`, the ids its own entity got, so that
    /// every client names its abilities alike, and `social_id`, the id its own entity carries (the
    /// local account id). `None`, logged, when the builder fails, a bug.
    #[must_use]
    pub fn others_entity(
        &self,
        profile: &PlayerProfile,
        ids: &OwnIds,
        social_id: i64,
    ) -> Option<Vec<u8>> {
        self.players
            .others_entity(profile, ids, social_id)
            .inspect_err(
                |error| error!(%error, "the others' entity of a player could not be built"),
            )
            .ok()
    }

    /// What the other players get when a player switches to `profile.active_class`: the
    /// components of a `WORLD_ENTITY_UPDATE` of its entity as `(wire, body)` pairs, each body the
    /// one its others' entity ([`HubEntry::others_entity`]) then holds, the abilities named by
    /// `ids` as there ([`PlayerBuilder::class_change_components`]). The world host sends them in
    /// the order of the official update. `None`, logged, when the builder fails, a bug.
    #[must_use]
    pub fn class_change_components(
        &self,
        profile: &PlayerProfile,
        ids: &OwnIds,
    ) -> Option<Vec<(u64, Vec<u8>)>> {
        self.players
            .class_change_components(profile, ids)
            .inspect_err(|error| {
                error!(%error, "the others' view of a class switch could not be built");
            })
            .ok()
    }

    /// The own-entity components a class switch rewrites for a player now in
    /// `profile.active_class`, with fresh ids for its abilities from `ids`
    /// ([`PlayerBuilder::class_switch`]). `None`, logged, when the builder fails, a bug.
    #[must_use]
    pub fn class_switch(
        &self,
        profile: &PlayerProfile,
        ids: &OwnIds,
    ) -> Option<Vec<(u64, Vec<u8>)>> {
        self.players
            .class_switch(profile, ids)
            .inspect_err(|build| error!(%build, "the class switch could not be built"))
            .ok()
    }

    /// What a `WORLD_ENTITY_UPDATE` of the player's entity carries when the player of `before`,
    /// whose own entity got `before_ids`, becomes the player of `after` with `after_ids` in place:
    /// a level up, a newly chosen collectable or a class switch, each item that stays at its slot
    /// with its id ([`PlayerBuilder::changes`]). `None`, logged, when the builder fails, a bug.
    #[must_use]
    pub fn changes(
        &self,
        before: &PlayerProfile,
        before_ids: &OwnIds,
        after: &PlayerProfile,
        after_ids: &OwnIds,
    ) -> Option<Changes> {
        self.players
            .changes(before, before_ids, after, after_ids)
            .inspect_err(|error| error!(%error, "the player's changes could not be built"))
            .ok()
    }

    /// The indices into [`OwnIds::embedded`] whose item differs between the player of `before`
    /// and of `after`, each to get a fresh id ([`PlayerBuilder::renewed_roles`]).
    #[must_use]
    pub fn renewed_roles(&self, before: &PlayerProfile, after: &PlayerProfile) -> Vec<usize> {
        self.players.renewed_roles(before, after)
    }

    /// The index into [`OwnIds::embedded`] of the id the collectable bound at slot type
    /// `slot_type` has ([`PlayerBuilder::collectable_role`]); `None` for a slot no built player
    /// holds.
    #[must_use]
    pub fn collectable_role(&self, slot_type: usize) -> Option<usize> {
        self.players.collectable_role(slot_type)
    }

    /// The collections' body (0x1BC) of the player of `profile`
    /// ([`PlayerBuilder::collections_body`]). `None`, logged, when the builder fails, a bug.
    #[must_use]
    pub fn collections(&self, profile: &PlayerProfile) -> Option<Vec<u8>> {
        self.players
            .collections_body(profile)
            .inspect_err(|build| error!(%build, "the collections could not be built"))
            .ok()
    }

    /// Whether the collectable of kind `kind` (a `KCollectionType`) keyed `key` is one a built
    /// player may hold on its bar ([`PlayerBuilder::collectable`]).
    #[must_use]
    pub fn is_collectable(&self, kind: i64, key: &str) -> bool {
        self.players.collectable(kind, key).is_some()
    }

    /// The body of the mastery component `wire` (0x1C4 or 0x360) of `mastery` for the own entity
    /// and for the others' view of it ([`PlayerBuilder::mastery_body`], [`libretrv_entity::others_body`]). `None`,
    /// logged, when the builder fails, a bug.
    #[must_use]
    pub fn mastery(&self, wire: u64, mastery: &MasteryShown) -> Option<(Vec<u8>, Vec<u8>)> {
        let own = self
            .players
            .mastery_body(wire, mastery)
            .inspect_err(|build| error!(%build, "the mastery could not be built"))
            .ok()?;
        let others = libretrv_entity::others_body(wire, &own)
            .inspect_err(|error| error!(%error, "the others' mastery could not be built"))
            .ok()?;
        Some((own, others))
    }

    /// The class progression's body (0x14) of the player of `profile`
    /// ([`PlayerBuilder::class_progress_body`]). `None`, logged, when the builder fails, a bug.
    #[must_use]
    pub fn class_progress(&self, profile: &PlayerProfile) -> Option<Vec<u8>> {
        self.players
            .class_progress_body(profile)
            .inspect_err(|build| error!(%build, "the class progression could not be built"))
            .ok()
    }

    /// The equipment component's body (0x84) of the player of `profile` whose chosen block is at
    /// global inventory slot `placeable` ([`PlayerBuilder::equipment_body`]). `None`, logged, when
    /// the builder fails, a bug.
    #[must_use]
    pub fn equipment(&self, profile: &PlayerProfile, placeable: Option<i64>) -> Option<Vec<u8>> {
        self.players
            .equipment_body(profile, placeable)
            .inspect_err(|build| error!(%build, "the equipment could not be built"))
            .ok()
    }

    /// What a new player holds ([`PlayerBuilder::starter_items`] of the starter class): libretrv-world
    /// places it at the first join of an account that holds nothing
    /// (`libretrv_world::PlayerSeed::with_starter_items`).
    #[must_use]
    pub fn starter_items(&self) -> Vec<(ContainerKind, usize, ItemStack)> {
        self.players.starter_items(self.starter)
    }

    /// This entry putting each account trvd first loads holding nothing on the new-account start
    /// `start` (`libretrv_world::new_start`, `world.new_account_start`; trvd's: data/new_account.yaml's
    /// with `world.tutorial` and `world.starter_cornerstone`), with the weapons of
    /// [`HubEntry::starter_items`] (new accounts start owning the starter class; not when they
    /// begin in the tutorial, whose class pick gives the class and its weapon, OBSERVED an empty
    /// class inventory at its entry), and only the stacks of items `items` has (every stack for
    /// content that read no items). Without it, as [`HubEntry::new`] makes it, every account keeps
    /// the older start.
    #[must_use]
    pub fn with_new_start(mut self, start: NewStart, items: &ItemCatalog) -> Self {
        let tutorial = start.tutorial;
        let weapons = self.starter_items().into_iter();
        let weapons = weapons.filter(|(kind, ..)| *kind == ContainerKind::Class && !tutorial);
        let start = start.with_starter(weapons);
        let start = start.keeping(|stack| {
            let kept = items.is_empty() || items.get(&stack.prefab).is_some();
            if !kept {
                warn!(item = %stack.prefab, "a new account's starter item the install lacks; left out");
            }
            kept
        });
        self.new_start = Some(start);
        self
    }

    /// The new-account start ([`HubEntry::with_new_start`]), when fresh accounts go on it.
    #[must_use]
    pub fn new_start(&self) -> Option<&NewStart> {
        self.new_start.as_ref()
    }

    /// The profile of an entry trvd did not fill in: no name, the starter class (without one the
    /// builder's first), standing on the spawn block, holding nothing.
    fn fallback(&self, entry: &EntryContext) -> PlayerProfile {
        let [x, y, z] = entry.spawn_point;
        let position = [x as f32 + 0.5, y as f32, z as f32 + 0.5];
        let class = self
            .starter
            .or_else(|| self.players.classes().next())
            .unwrap_or_default();
        PlayerProfile::new("", class, position)
    }

    /// The messages of `phase` for `entry`, with its values filled in and, in the own line,
    /// `own_entity`.
    fn render(
        &self,
        phase: usize,
        entry: &EntryContext,
        own_entity: Option<&Bytes>,
    ) -> Vec<RawMessage> {
        let ids = Ids::new(self.captured_own, &self.entities, entry);
        self.script[phase]
            .iter()
            .filter_map(|slot| self.message(*slot, &ids, own_entity, entry))
            .collect()
    }

    /// The message of `slot` for the entry `ids` describes, the Daily Bonus service on the
    /// context's weekday, the service holding a 0x2E6 with the context's contests, the one
    /// holding a 0x24E with its hourly challenge, the one holding a 0xE4 with its world's zone
    /// records and the one holding a 0x2FA with its live events.
    fn message(
        &self,
        slot: Slot,
        ids: &Ids,
        own_entity: Option<&Bytes>,
        entry: &EntryContext,
    ) -> Option<RawMessage> {
        Some(match slot {
            Slot::Descriptor => {
                let mut descriptor = self.descriptor.as_ref()?.filled(ids);
                let clocked = (entry.world_time)
                    .and_then(|time| crate::protocol::with_world_time(&descriptor.world, time));
                if let Some(world) = clocked {
                    descriptor.world = world.into();
                } else if entry.world_time.is_some() {
                    warn!("the world definition did not read; its clock went as built");
                }
                let liked = (entry.world_likes)
                    .and_then(|likes| crate::protocol::with_world_likes(&descriptor.world, likes));
                if let Some(world) = liked {
                    descriptor.world = world.into();
                }
                descriptor.encode()
            }
            Slot::Service(at) => {
                let bonus = self.daily_bonus.as_ref().filter(|(bonus, _)| *bonus == at);
                let today = bonus.zip(entry.weekday.and_then(|day| usize::try_from(day).ok()));
                let today = today.and_then(|((_, days), day)| days.get(day));
                let service = today.or(self.services.get(at))?;
                let trvds = [
                    (self.contests, CONTESTS, &entry.contests),
                    (self.challenge, CHALLENGE, &entry.challenge),
                    (self.permissions, PERMISSIONS, &entry.world_permissions),
                    (self.schedule, SCHEDULE, &entry.live_events),
                ];
                let mut ours: Option<Part<ServiceEntity>> = None;
                for (holder, wire, body) in trvds {
                    let Some(body) = body.as_deref().filter(|_| holder == Some(at)) else {
                        continue;
                    };
                    let base = ours.as_ref().unwrap_or(service);
                    ours = with_component(base, wire, body).or(ours);
                }
                let built = entry.service_bodies.iter();
                for (_, wire, body) in built.filter(|(id, ..)| *id == service.part.id) {
                    let base = ours.as_ref().unwrap_or(service);
                    ours = with_component(base, *wire, body).or(ours);
                }
                ours.as_ref().unwrap_or(service).filled(ids).encode()
            }
            Slot::Notice(at) => self.notices.get(at)?.encode(),
            Slot::Permission => self.permission.as_ref()?.filled(ids).encode(),
            Slot::Spawn(at) => self.spawn_burst.get(at)?.filled(ids).encode(),
            Slot::Captured(at) => self.captured.get(at)?.render(ids),
            Slot::Own => {
                let mut own = self.own.filled(ids);
                own.own_entity = own_entity.map(|bytes| Blob::new(OWN_ENTITY_CODEC, bytes.clone()));
                own.encode()
            }
        })
    }
}

/// The made-up `trv-world-entry/2` file of [`HubEntry::synthetic`].
fn synthetic_file() -> CapturedEntryContent {
    let world_data = RawMessage {
        type_id: wire::WorldData::TYPE_ID,
        fields: vec![libretrv_codec::RawField::int(0, SYNTHETIC_WORLD)],
    };
    let loaded = RawMessage {
        type_id: wire::WorldLocalPlayerLoaded::TYPE_ID,
        fields: vec![libretrv_codec::RawField::uint(0, SYNTHETIC_OWN)],
    };
    let line = |phase: &str, message: &RawMessage, subst: serde_json::Value| {
        let bytes = message
            .encode()
            .expect("the synthetic entry's messages encode");
        serde_json::json!({
            "type": "message",
            "phase": phase,
            "type_id": format!("0x{:08X}", message.type_id),
            "bytes": encode_base64(&bytes),
            "subst": subst,
        })
    };
    let mut own = line(
        "player_loaded",
        &loaded,
        serde_json::json!([{"field": 0, "kind": "entity"}]),
    );
    own["own_entity"] = "built".into();
    let records = [
        serde_json::json!({
            "type": "meta",
            "format": "trv-world-entry/2",
            "own_entity": SYNTHETIC_OWN,
            "own_entity_source": "built",
            "complete": true,
        }),
        line(
            "world_data",
            &world_data,
            serde_json::json!([{"field": 0, "kind": "world"}]),
        ),
        own,
        serde_json::json!({"type": "end", "messages": 2}),
    ];
    let text: String = records.iter().map(|record| format!("{record}\n")).collect();
    CapturedEntryContent::read(
        std::io::Cursor::new(text),
        std::path::Path::new("synthetic.world-shared.jsonl"),
    )
    .expect("the synthetic entry is a trv-world-entry/2 file")
}

/// Hub entries for the tests of other modules: made-up values only, no install.
#[cfg(test)]
pub(crate) mod testing {
    use libretrv_codec::{RawField, RawValue, ResultValue};

    use super::*;

    /// The entity id the capture of [`shared_file`] gave its player.
    const CAPTURED_OWN: u64 = 0x0102_0304_0506;

    /// A line of an entry file holding `message` of `phase`, `extra` added to its record.
    fn line(phase: &str, message: &RawMessage, extra: &str) -> String {
        format!(
            r#"{{"type":"message","phase":"{phase}","type_id":"0x{:08X}","bytes":"{}"{extra}}}"#,
            message.type_id,
            encode_base64(&message.encode().unwrap())
        )
    }

    /// A shared entry in the form `trvcap world-entry --without-own-entity` writes:
    /// `WORLD_DATA`, then the own `WORLD_LOCAL_PLAYER_LOADED` without field 2 but with field 3 (a
    /// result, code 1), marked for the builder, and a message after it.
    pub(crate) fn shared_file() -> CapturedEntryContent {
        let data = RawMessage {
            type_id: wire::WorldData::TYPE_ID,
            fields: vec![RawField::int(0, -81_000)],
        };
        let loaded = RawMessage {
            type_id: wire::WorldLocalPlayerLoaded::TYPE_ID,
            fields: vec![
                RawField::uint(0, CAPTURED_OWN),
                RawField::new(
                    3,
                    RawValue::Result(Box::new(ResultValue {
                        code: 1,
                        text: Bytes::new(),
                    })),
                ),
            ],
        };
        let after = RawMessage {
            type_id: wire::WorldPermissionState::TYPE_ID,
            fields: vec![RawField::uint(0, 10_000_001)],
        };
        let lines = [
            format!(
                r#"{{"type":"meta","format":"trv-world-entry/2","own_entity":{CAPTURED_OWN},"complete":true,"own_entity_source":"built"}}"#
            ),
            line(
                "world_data",
                &data,
                r#","subst":[{"field":0,"kind":"world"}]"#,
            ),
            line(
                "player_loaded",
                &loaded,
                r#","subst":[{"field":0,"kind":"entity"}],"own_entity":"built""#,
            ),
            line(
                "player_loaded",
                &after,
                r#","subst":[{"field":0,"kind":"account"}]"#,
            ),
            r#"{"type":"end","messages":3}"#.to_owned(),
        ];
        let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
        CapturedEntryContent::read(
            std::io::Cursor::new(text),
            std::path::Path::new("synthetic.world-shared.jsonl"),
        )
        .unwrap()
    }

    /// The synthetic shared entry of [`shared_file`] with players built by `players`, new ones
    /// starting in `starter`, the host's starter class (`None`: every class is available).
    pub(crate) fn hub(players: PlayerBuilder, starter: Option<i64>) -> HubEntry {
        HubEntry::new(&shared_file(), Arc::new(players), starter).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use libretrv_codec::wire::{Reader, put_varint, zigzag_encode};
    use libretrv_codec::{RawField, RawValue};
    use libretrv_entity::{EntityView, Val};
    use libretrv_store::WorldKind;

    use super::*;
    use crate::protocol;

    /// The capture's own entity, world and account pseudonym; another entity, a pet the player
    /// owns, and two services, one with the id trvd's players start from.
    const OWN: u64 = 424_242;
    const WORLD: i64 = -81_000;
    const ACCOUNT: u64 = 10_000_001;
    const NPC: u64 = 7_001;
    const PET: u64 = 7_002;
    const GLYPH: u64 = 900_000_000_000_077;
    /// The entries' local account id, the own entity's social id: `WORLD_PERMISSION_STATE`'s key.
    const SOCIAL: u64 = 7;

    /// An entity blob: kind byte, zigzag id, then `rest`.
    fn blob(kind: u8, id: u64, rest: &[u8]) -> Vec<u8> {
        let mut out = vec![kind];
        put_varint(&mut out, zigzag_encode(id as i64));
        out.extend_from_slice(rest);
        out
    }

    fn header_id(bytes: &[u8]) -> u64 {
        u64::try_from(Reader::new(&bytes[1..]).read_zigzag().unwrap()).unwrap()
    }

    fn line(phase: &str, message: &RawMessage, subst: &str) -> String {
        format!(
            r#"{{"type":"message","phase":"{phase}","type_id":"0x{:08X}","bytes":"{}","subst":[{subst}]}}"#,
            message.type_id,
            encode_base64(&message.encode().unwrap())
        )
    }

    fn message(type_id: u32, fields: Vec<RawField>) -> RawMessage {
        RawMessage { type_id, fields }
    }

    /// A shared entry with every part: a column manifest and a column; `WORLD_DATA` with its
    /// world object, an event about another entity, three spawns (the second a pet of the player,
    /// the third in a negative cell); after `WORLD_READY` two notices, the permission state, an
    /// event naming the player, three services (ids 9, 1 and 2, the last without a name), the
    /// own line and an update after it. `extra` lines go before the own line.
    fn rich_lines(extra: &[String]) -> Vec<String> {
        let reference = |x| wire::MapdataColumnRef {
            x: Some(x),
            unknown_1: None,
            z: None,
            unknown_fields: Vec::new(),
        };
        let manifest = wire::MapdataColumnManifest {
            columns: vec![reference(16)],
            unknown_fields: Vec::new(),
        }
        .to_raw();
        let column = message(
            wire::WorldMapData::TYPE_ID,
            vec![
                RawField::uint(0, 16),
                RawField::bytes(2, vec![0x78, 0x01, 0x03, 0x00]),
                RawField::uint(4, 1),
            ],
        );
        let mut object = vec![0x04];
        object.extend(WORLD.to_le_bytes());
        object.extend(b"\x04$Hub");
        let data = message(
            wire::WorldData::TYPE_ID,
            vec![RawField::int(0, WORLD), RawField::bytes(1, object)],
        );
        let event = message(
            wire::WorldNetEvent::TYPE_ID,
            vec![
                RawField::uint(0, NPC),
                RawField::bytes(1, vec![0x00]),
                RawField::text(2, "SetMode"),
            ],
        );
        let npc = message(
            wire::WorldSpawnEntity::TYPE_ID,
            vec![
                RawField::uint(0, NPC),
                RawField::bytes(1, blob(0x4e, NPC, b"\x02\x2e\x00")),
                RawField::text(2, "npc/zq_madeup"),
                RawField::uint(3, 48),
            ],
        );
        let mut pet_rest = b"\x0c".to_vec();
        pet_rest.extend(OWN.to_le_bytes());
        let pet = message(
            wire::WorldSpawnEntity::TYPE_ID,
            vec![
                RawField::uint(0, PET),
                RawField::bytes(1, blob(0x4e, PET, &pet_rest)),
                RawField::uint(6, OWN),
            ],
        );
        let below = message(
            wire::WorldSpawnEntity::TYPE_ID,
            vec![
                RawField::uint(0, NPC + 2),
                RawField::bytes(1, blob(0x4e, NPC + 2, b"\x1e")),
                RawField::int(3, -32),
                RawField::int(5, -16),
            ],
        );
        let notice = |key: &str| {
            message(
                wire::WorldLocalizedNotice::TYPE_ID,
                vec![
                    RawField::text(0, "en"),
                    RawField::text(1, key),
                    RawField::text(2, "Zq made-up text"),
                ],
            )
        };
        let permission = message(
            wire::WorldPermissionState::TYPE_ID,
            vec![
                RawField::uint(0, ACCOUNT),
                RawField::uint(1, 3),
                RawField::uint(2, 3),
                RawField::uint(3, 3),
            ],
        );
        let privilege = message(
            wire::WorldNetEvent::TYPE_ID,
            vec![
                RawField::uint(0, OWN),
                RawField::bytes(1, vec![0x00]),
                RawField::text(2, "SetEffectivePrivilegeLevel"),
            ],
        );
        let service = |id: u64, kind: u8, name: Option<&str>| {
            let mut fields = vec![
                RawField::uint(0, id),
                RawField::bytes(1, blob(kind, id, b"\x00\x1e")),
            ];
            fields.extend(name.map(|name| RawField::text(2, name)));
            message(wire::WorldServiceState::TYPE_ID, fields)
        };
        let loaded = message(
            wire::WorldLocalPlayerLoaded::TYPE_ID,
            vec![RawField::uint(0, OWN)],
        );
        let after = message(
            wire::WorldEntityUpdate::TYPE_ID,
            vec![RawField::uint(0, NPC), RawField::bytes(1, vec![0x2e, 0x00])],
        );
        let entity = r#"{"field":0,"kind":"entity"},{"field":1,"kind":"entity_header"}"#;
        let mut own_line = line("player_loaded", &loaded, r#"{"field":0,"kind":"entity"}"#);
        own_line.pop();
        own_line.push_str(r#","own_entity":"built"}"#);
        let mut lines = vec![
            format!(
                r#"{{"type":"meta","format":"trv-world-entry/2","own_entity":{OWN},"own_entity_source":"built","complete":true,"missing":[]}}"#
            ),
            line("map_data", &manifest, ""),
            line("map_data", &column, ""),
            line(
                "world_data",
                &data,
                r#"{"field":0,"kind":"world"},{"field":1,"kind":"world_fixed64","at":1}"#,
            ),
            line("world_data", &event, r#"{"field":0,"kind":"entity"}"#),
            line("world_data", &npc, entity),
            line(
                "world_data",
                &pet,
                r#"{"field":0,"kind":"entity"},{"field":1,"kind":"entity_header"},{"field":1,"kind":"entity_fixed64","at":4},{"field":6,"kind":"entity"}"#,
            ),
            line("world_data", &below, entity),
            line("player_loaded", &notice("$ZqKeyOne"), ""),
            line("player_loaded", &notice("$ZqKeyTwo"), ""),
            line(
                "player_loaded",
                &permission,
                r#"{"field":0,"kind":"account"}"#,
            ),
            line(
                "player_loaded",
                &privilege,
                r#"{"field":0,"kind":"entity"}"#,
            ),
            line(
                "player_loaded",
                &service(9, 0x36, Some("exampleservice")),
                entity,
            ),
            line(
                "player_loaded",
                &service(1, 0x36, Some("respawnzq")),
                entity,
            ),
            line("player_loaded", &service(2, 0x22, None), entity),
        ];
        lines.extend(extra.iter().cloned());
        lines.push(own_line);
        lines.push(line(
            "player_loaded",
            &after,
            r#"{"field":0,"kind":"entity"}"#,
        ));
        lines.push(format!(
            r#"{{"type":"end","messages":{},"bytes":0}}"#,
            lines.len() - 1
        ));
        lines
    }

    fn read(lines: &[String]) -> CapturedEntryContent {
        let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
        CapturedEntryContent::read(
            std::io::Cursor::new(text),
            std::path::Path::new("made-up.world-shared.jsonl"),
        )
        .unwrap()
    }

    fn hub(lines: &[String]) -> HubEntry {
        HubEntry::new(&read(lines), Arc::new(PlayerBuilder::synthetic()), Some(0)).unwrap()
    }

    fn entry(entity_id: u64) -> EntryContext {
        EntryContext::new(3, "hub", WorldKind::Hub, 7, GLYPH, entity_id, [63, 85, 64])
    }

    fn types(messages: &[RawMessage]) -> Vec<u32> {
        messages.iter().map(|m| m.type_id).collect()
    }

    /// A fresh account's cut (na: f0 alone, 10 of 10 entries; the November hub's f0 not marked as
    /// the account) gives every player the established account's 3, 3, 3 (aw: 16 of 16) over its
    /// own account, so the Marketplace, trading and the club chest's window open whichever cut the
    /// entry came from.
    #[test]
    fn every_entry_opens_the_market_trade_and_club_chest_gates() {
        let kind = wire::WorldPermissionState::TYPE_ID;
        let fresh = message(kind, vec![RawField::uint(0, ACCOUNT)]);
        let fresh = line("player_loaded", &fresh, "");
        let tag = format!("\"type_id\":\"0x{kind:08X}\"");
        let lines = rich_lines(&[]).into_iter();
        let lines: Vec<String> = lines
            .map(|line| {
                if line.contains(&tag) {
                    fresh.clone()
                } else {
                    line
                }
            })
            .collect();
        let loaded = hub(&lines).player_loaded_messages(&entry(OWN + 1));
        let permission = loaded.iter().find(|m| m.type_id == kind).unwrap();
        let permission = wire::WorldPermissionState::from_raw(permission).unwrap();
        let gates = (
            permission.unknown_1,
            permission.unknown_2,
            permission.unknown_3,
        );
        assert_eq!(permission.account_id, Some(SOCIAL));
        assert_eq!(gates, (Some(3), Some(3), Some(3)));
    }

    #[test]
    fn every_part_is_held_typed_and_gets_trvds_values() {
        let hub = hub(&rich_lines(&[]));
        let summary = hub.summary();
        assert_eq!(
            summary,
            HubEntrySummary {
                descriptor: true,
                atlas: false,
                services: 3,
                notices: 2,
                permission: true,
                spawns: 3,
                plots: 0,
                captured: 5,
                untyped: 0,
            }
        );
        assert_eq!(
            summary.to_string(),
            "the descriptor, 3 services (no atlas), 2 notices, the permission state, 3 spawns held \
             typed (0 plots); 5 messages as captured (0 of a typed kind)"
        );
        assert_eq!(hub.highest_entity_id(), OWN);
        // The model, as the capture holds it.
        assert_eq!(hub.descriptor().unwrap().world_id, Some(WORLD));
        let services: Vec<(u64, bool)> = hub
            .services()
            .map(|service| (service.id, service.name.is_some()))
            .collect();
        assert_eq!(services, [(9, true), (1, true), (2, false)]);
        assert_eq!(hub.notices()[1].key, "$ZqKeyTwo");
        assert_eq!(hub.permission().unwrap().account_id, Some(ACCOUNT));
        let owners: Vec<Option<u64>> = hub.spawn_burst().map(|s| s.owner_entity_id).collect();
        assert_eq!(owners, [None, Some(OWN), None]);

        // An entry: trvd's world id, its player's entity id and Glyph account id.
        let player = OWN + 1;
        let at = entry(player);
        let world = protocol::wire_world_id(3);
        assert_eq!(
            types(&hub.map_data_messages(&at)),
            [
                wire::MapdataColumnManifest::TYPE_ID,
                wire::WorldMapData::TYPE_ID
            ]
        );
        assert_eq!(hub.map_columns().len(), 1);
        let data = hub.world_data_messages(&at);
        assert_eq!(
            types(&data),
            [
                wire::WorldData::TYPE_ID,
                wire::WorldNetEvent::TYPE_ID,
                wire::WorldSpawnEntity::TYPE_ID,
                wire::WorldSpawnEntity::TYPE_ID,
                wire::WorldSpawnEntity::TYPE_ID
            ]
        );
        let descriptor = wire::WorldData::from_raw(&data[0]).unwrap();
        assert_eq!(descriptor.world_id, Some(world));
        assert_eq!(descriptor.world[1..9], world.to_le_bytes());
        assert_eq!(&descriptor.world[9..], b"\x04$Hub");
        let pet = wire::WorldSpawnEntity::from_raw(&data[3]).unwrap();
        assert_eq!(
            (pet.entity_id, pet.owner_entity_id),
            (Some(PET), Some(player))
        );
        assert_eq!(header_id(&pet.entity), PET);
        assert!(pet.entity.ends_with(&player.to_le_bytes()));
        let below = wire::WorldSpawnEntity::from_raw(&data[4]).unwrap();
        assert_eq!((below.cell_x, below.cell_z), (Some(-32), Some(-16)));

        let loaded = hub.player_loaded_messages(&at);
        assert_eq!(
            types(&loaded),
            [
                wire::WorldLocalizedNotice::TYPE_ID,
                wire::WorldLocalizedNotice::TYPE_ID,
                wire::WorldPermissionState::TYPE_ID,
                wire::WorldNetEvent::TYPE_ID,
                wire::WorldServiceState::TYPE_ID,
                wire::WorldServiceState::TYPE_ID,
                wire::WorldServiceState::TYPE_ID,
                wire::WorldLocalPlayerLoaded::TYPE_ID,
                // The respawn gate open, then the capture's update.
                wire::WorldEntityUpdate::TYPE_ID,
                wire::WorldEntityUpdate::TYPE_ID
            ]
        );
        let permission = wire::WorldPermissionState::from_raw(&loaded[2]).unwrap();
        assert_eq!(permission.account_id, Some(SOCIAL));
        assert_eq!(
            loaded[3].field(0).unwrap().value,
            RawValue::Varint(player),
            "the event about the player names it"
        );
        let service = wire::WorldServiceState::from_raw(&loaded[5]).unwrap();
        assert_eq!(
            (service.entity_id, header_id(&service.entity)),
            (Some(1), 1)
        );
        let own = wire::WorldLocalPlayerLoaded::from_raw(&loaded[7]).unwrap();
        assert_eq!(own.entity_id, player);
        assert_eq!(loaded[7].field(0).unwrap().wire, 3);
        let blob = own.own_entity.unwrap().bytes;
        let entity = EntityView::parse(&blob).unwrap();
        assert_eq!(u64::try_from(entity.id()), Ok(player));
        assert_eq!(entity.component(0x14).unwrap().field(2), Some(Val::Int(0)));

        // A player whose id the capture gave a service: the service takes the capture's own id.
        let loaded = hub.player_loaded_messages(&entry(1));
        let service = wire::WorldServiceState::from_raw(&loaded[5]).unwrap();
        assert_eq!(
            (service.entity_id, header_id(&service.entity)),
            (Some(OWN), OWN)
        );
        let own = wire::WorldLocalPlayerLoaded::from_raw(&loaded[7]).unwrap();
        assert_eq!(own.entity_id, 1);
        assert_eq!(loaded[7].field(0).unwrap().value, RawValue::Varint(1));
    }

    /// An entry with a weekday opens the Welcome screen with `OnLoginBonus` after the own line,
    /// but not in a tutorial world (OBSERVED: none at the tutorial's entry).
    #[test]
    fn a_tutorial_entry_opens_no_welcome_screen() {
        let hub = HubEntry::synthetic(None).unwrap();
        let welcomes = |kind| {
            let mut at = EntryContext::new(1, "w", kind, 1, GLYPH, OWN, [0; 3]);
            at.weekday = Some(2);
            let loaded = hub.player_loaded_messages(&at);
            loaded.iter().any(|message| {
                wire::WorldNetEvent::from_raw(message)
                    .is_ok_and(|event| event.event_name == "OnLoginBonus")
            })
        };
        assert!(welcomes(WorldKind::Hub));
        assert!(welcomes(WorldKind::Adventure));
        assert!(!welcomes(WorldKind::Tutorial));
    }

    #[test]
    fn the_captured_atlas_gives_way_to_trvds_and_the_rest_of_its_service_stays() {
        use libretrv_entity::{Body, EntityBuilder, ObjectBuilder};

        // A captured atlas of one made-up item, in a service beside another component.
        let mut item = ObjectBuilder::new("portalmapitem").unwrap();
        item.set(0, Val::Str("zq".into()))
            .unwrap()
            .set(2, Val::I64(-7))
            .unwrap();
        let mut mapping = ObjectBuilder::new("portalmapping").unwrap();
        mapping.set(0, Val::List(vec![item.into_val()])).unwrap();
        let mut captured_atlas = Body::new(crate::world::content::ATLAS_SERVICE).unwrap();
        captured_atlas.set(0, mapping.into_val()).unwrap();
        let mut dungeons = Body::new(0x264).unwrap();
        dungeons.set(0, Val::Map(Vec::new())).unwrap();
        let mut builder = EntityBuilder::new(0x36, 12);
        builder.push(&dungeons).push(&captured_atlas);
        let entity = builder.assemble();
        let atlas_service = message(
            wire::WorldServiceState::TYPE_ID,
            vec![
                RawField::uint(0, 12),
                RawField::bytes(1, entity),
                RawField::text(2, "AtlasPortalService"),
            ],
        );
        let subst = r#"{"field":0,"kind":"entity"},{"field":1,"kind":"entity_header"}"#;
        let hub = hub(&rich_lines(&[line("player_loaded", &atlas_service, subst)]));
        assert!(hub.summary().atlas);
        assert!(
            hub.summary()
                .to_string()
                .contains("4 services (trvd's atlas)")
        );
        let served = hub
            .services()
            .find(|service| service.id == 12)
            .unwrap()
            .entity
            .clone();
        let view = EntityView::parse(&served).unwrap();
        assert_eq!((view.kind(), view.id()), (0x36, 12));
        let wires: Vec<u64> = view.wires().collect();
        assert_eq!(wires, [0x264, crate::world::content::ATLAS_SERVICE]);
        assert_eq!(view.component(0x264).unwrap().body(), dungeons.encode());
        assert_eq!(
            view.component(crate::world::content::ATLAS_SERVICE)
                .unwrap()
                .body(),
            crate::world::content::atlas_body()
        );
        // The other services are as captured, and the atlas's service takes trvd's id.
        let loaded = hub.player_loaded_messages(&entry(OWN + 1));
        let state = loaded
            .iter()
            .filter_map(|m| wire::WorldServiceState::from_raw(m).ok())
            .find(|state| state.service_name.as_deref() == Some("AtlasPortalService"))
            .unwrap();
        assert_eq!(
            state.entity_id,
            Some(header_id(&state.entity)),
            "the header names the service"
        );
        // An adventure world's entry carries it too.
        let adventure = hub.adventure(hub.descriptor().unwrap().clone(), &[]);
        assert!(adventure.services().any(|service| service.entity == served));
        // With its dungeons on the map: trvd's worldmapdungeon in the same service, the atlas
        // and the header as before.
        let map = crate::world::content::dungeon_map_body(&[crate::world::content::MapRecord {
            hex: libretrv_world::zones::Hex::new(2, -1),
            class: libretrv_world::dungeons::KitClass::Lair,
            at: [400, 80, -200],
            origin: [400, 80, -200],
            upper: false,
            bare: false,
        }]);
        let adventure =
            hub.adventure_with_dungeons(hub.descriptor().unwrap().clone(), &[], Some(&map), None);
        let service = adventure
            .services()
            .find(|service| service.id == 12)
            .unwrap();
        let view = EntityView::parse(&service.entity).unwrap();
        assert_eq!((view.kind(), view.id()), (0x36, 12));
        assert_eq!(view.wires().collect::<Vec<_>>(), wires);
        assert_eq!(view.component(0x264).unwrap().body(), map);
        assert_eq!(
            view.component(crate::world::content::ATLAS_SERVICE)
                .unwrap()
                .body(),
            crate::world::content::atlas_body()
        );
    }

    /// A prime world's entry lists the Crystal gear service after its others, under the first id
    /// above theirs; its 0x40A holds loot.yaml's rows and each level's pieces by item type name
    /// (`protocol::crystal_gear_entity`).
    #[test]
    fn a_prime_world_entry_lists_the_crystal_gear_service() {
        use libretrv_content::binfab::{Value, parse_sections};
        use libretrv_content::tables::{ItemDef, item_type};
        let crystal = &libretrv_world::data::Data::builtin().loot().gear.crystal;
        let piece = |path: &str, kind| ItemDef {
            item_type: kind,
            ..ItemDef::new(path)
        };
        let items = ItemCatalog::from_items(vec![
            piece("equipment/geode/crystal_helm_drop_05", item_type::HAT),
            piece("equipment/geode/crystal_face_drop_05", item_type::FACE),
        ]);
        let hub = hub(&rich_lines(&[]));
        let adventure = hub.adventure(hub.descriptor().unwrap().clone(), &[]);
        let last = adventure
            .services()
            .map(|service| service.id)
            .max()
            .unwrap();
        let prime = adventure.with_own_service(protocol::CRYSTAL_GEAR_SERVICE, |id| {
            protocol::crystal_gear_entity(id, crystal, &items)
        });
        let loaded = prime.player_loaded_messages(&entry(OWN + 1));
        let mut states = loaded
            .iter()
            .filter_map(|m| wire::WorldServiceState::from_raw(m).ok());
        let state = states.next_back().unwrap();
        assert_eq!(
            (state.service_name.as_deref(), state.entity_id),
            (Some(protocol::CRYSTAL_GEAR_SERVICE), Some(last + 1))
        );
        let view = EntityView::parse(&state.entity).unwrap();
        assert_eq!((view.kind(), view.id()), (0x36, (last + 1).cast_signed()));
        let path = view.component(0).unwrap().body();
        assert!(path.windows(9).any(|at| at == b"prime_cry"));
        let body = view.component(protocol::CRYSTAL_GEAR_COMPONENT).unwrap();
        let doc = parse_sections(body.body());
        assert!(doc.is_complete());
        let root = doc.root().unwrap();
        assert_eq!(root.items(0).unwrap().len(), crystal.rows.len());
        let Some(Value::Map { entries, .. }) = root.get(1) else {
            panic!("no pieces map");
        };
        let (_, Value::Object(level_5)) = entries.iter().find(|(key, _)| *key == 26).unwrap()
        else {
            panic!("no Crystal 5 pieces");
        };
        let Some(Value::StringMap { entries, .. }) = level_5.get(0) else {
            panic!("no slots");
        };
        let slots: Vec<&[u8]> = entries.iter().map(|(name, _)| *name).collect();
        assert_eq!(slots, [&b"Face"[..], b"Hat"]);
    }

    #[test]
    fn an_adventure_entry_keeps_what_every_world_sends_and_leaves_the_hubs_world_out() {
        // The rich hub entry with a zone state among its world data and the two hub-only
        // services among its services.
        let service = |id: u64, name: &str| {
            message(
                wire::WorldServiceState::TYPE_ID,
                vec![
                    RawField::uint(0, id),
                    RawField::bytes(1, blob(0x36, id, b"\x00\x1e")),
                    RawField::text(2, name),
                ],
            )
        };
        let entity = r#"{"field":0,"kind":"entity"},{"field":1,"kind":"entity_header"}"#;
        let mut lines = rich_lines(&[
            line("player_loaded", &service(20, "invasion"), entity),
            line("player_loaded", &service(21, "progression"), entity),
        ]);
        let zone_state = RawMessage::empty(wire::WorldZoneState::TYPE_ID);
        let first_loaded = lines
            .iter()
            .position(|line| line.contains(r#""phase":"player_loaded""#))
            .unwrap();
        lines.insert(first_loaded, line("world_data", &zone_state, ""));
        let messages = lines.len() - 2;
        *lines.last_mut().unwrap() = format!(r#"{{"type":"end","messages":{messages},"bytes":0}}"#);
        let hub = hub(&lines);
        assert_eq!(hub.summary().services, 5);

        let world = protocol::wire_world_id(3);
        let descriptor = wire::WorldData {
            world_id: Some(world),
            world: b"\x04zq".to_vec().into(),
            ..Default::default()
        };
        let columns = [[0, 0], [-16, 0], [0, -16]];
        let adventure = hub.adventure(descriptor.clone(), &columns);
        assert_eq!(
            adventure.summary(),
            HubEntrySummary {
                descriptor: true,
                atlas: false,
                services: 3,
                notices: 2,
                permission: true,
                spawns: 0,
                plots: 0,
                captured: 6,
                untyped: 0,
            }
        );
        let player = OWN + 1;
        let at = entry(player);
        // The manifest of the entry's columns, then a stub of each, which the world fills.
        let map = adventure.map_data_messages(&at);
        assert_eq!(types(&map)[0], wire::MapdataColumnManifest::TYPE_ID);
        let listed: Vec<(i32, i32)> = wire::MapdataColumnManifest::from_raw(&map[0])
            .unwrap()
            .columns
            .iter()
            .map(|column| (column.x.unwrap_or(0), column.z.unwrap_or(0)))
            .collect();
        assert_eq!(listed, [(0, 0), (-16, 0), (0, -16)]);
        let stubs: Vec<[i32; 2]> = map[1..]
            .iter()
            .map(|stub| crate::world::columns::stub_origin(stub).unwrap())
            .collect();
        assert_eq!(stubs, columns);
        // Its own world data, the hub's zone state after it; none of the hub's entities.
        let data = adventure.world_data_messages(&at);
        assert_eq!(
            types(&data),
            [wire::WorldData::TYPE_ID, wire::WorldZoneState::TYPE_ID]
        );
        assert_eq!(wire::WorldData::from_raw(&data[0]).unwrap(), descriptor);
        // After WORLD_READY: the notices, the permission state, the player's privilege level,
        // the services but the hub's own two, and the own line with the player built in.
        let loaded = adventure.player_loaded_messages(&at);
        assert_eq!(
            types(&loaded),
            [
                wire::WorldLocalizedNotice::TYPE_ID,
                wire::WorldLocalizedNotice::TYPE_ID,
                wire::WorldPermissionState::TYPE_ID,
                wire::WorldNetEvent::TYPE_ID,
                wire::WorldServiceState::TYPE_ID,
                wire::WorldServiceState::TYPE_ID,
                wire::WorldServiceState::TYPE_ID,
                wire::WorldLocalPlayerLoaded::TYPE_ID,
                wire::WorldEntityUpdate::TYPE_ID,
            ]
        );
        // A player an admin made staff gets its privilege in that event (`account.privilege`).
        let mut staff = at.clone();
        staff.profile = Some(PlayerProfile::new("Zq", 0, [0.0; 3]).with_privilege(400));
        let event =
            wire::WorldNetEvent::from_raw(&adventure.player_loaded_messages(&staff)[3]).unwrap();
        assert_eq!(event.event_name, "SetEffectivePrivilegeLevel");
        assert_eq!(event.entity_id, player);
        assert_eq!(
            crate::world::net_event::parse_params(&event.params.bytes).unwrap(),
            [crate::world::net_event::Param::Int(400)]
        );
        let names: Vec<Option<String>> = loaded[4..7]
            .iter()
            .map(|service| {
                wire::WorldServiceState::from_raw(service)
                    .unwrap()
                    .service_name
            })
            .collect();
        assert_eq!(
            names,
            [
                Some("exampleservice".to_owned()),
                Some("respawnzq".to_owned()),
                None
            ]
        );
        assert_eq!(
            wire::WorldPermissionState::from_raw(&loaded[2])
                .unwrap()
                .account_id,
            Some(SOCIAL)
        );
        assert_eq!(loaded[3].field(0).unwrap().value, RawValue::Varint(player));
        let own = wire::WorldLocalPlayerLoaded::from_raw(&loaded[7]).unwrap();
        assert_eq!(own.entity_id, player);
        let blob = own.own_entity.unwrap().bytes;
        let entity = EntityView::parse(&blob).unwrap();
        assert_eq!(u64::try_from(entity.id()), Ok(player));
        // The hub entry is as it was.
        assert_eq!(hub.world_data_messages(&at).len(), 6);
    }

    /// The Drowned World's entry (notes/water/plan.md D1b test 3; OBSERVED conn 4 and conn 6,
    /// notes/water/travel-entry.md sections 6 and 10) from a hub of the 28 services in another order
    /// and two made-up ones: the 27 in its file's order, worldnpctags with its 0x3FE among them, the
    /// hub's own two left out and the made-up ones after; portalservice's 0xAC empty; no `OnLoginBonus`; the
    /// notices after the own line from the hub, before the permission state on a level switch.
    #[test]
    fn the_drowned_worlds_entry_sends_its_services_in_its_order_and_its_notices_by_source() {
        use crate::protocol::delves::station;
        let drowned = libretrv_world::worlds::WorldKey::of("drowned")
            .unwrap()
            .file();
        let entity = r#"{"field":0,"kind":"entity"},{"field":1,"kind":"entity_header"}"#;
        let service = |id: u64, name: &str| {
            let mut built = libretrv_entity::EntityBuilder::new(0x36, id.cast_signed());
            built.push_raw(0, Vec::new());
            if name == "portalservice" {
                built.push_raw(0xAC, station::portals_entry(&[(5, [1.0, 2.0, 3.0])]));
            }
            let fields = vec![
                RawField::uint(0, id),
                RawField::bytes(1, built.assemble()),
                RawField::text(2, name),
            ];
            line(
                "player_loaded",
                &message(wire::WorldServiceState::TYPE_ID, fields),
                entity,
            )
        };
        let mut hub_order: Vec<&str> = (drowned.entry.services.iter())
            .filter_map(Option::as_deref)
            .filter(|name| *name != "worldnpctags")
            .rev()
            .collect();
        hub_order.insert(3, "invasion");
        hub_order.insert(9, "progression");
        let extra: Vec<String> = (hub_order.iter().enumerate())
            .map(|(at, name)| service(10 + at as u64, name))
            .collect();
        let mut lines = rich_lines(&extra);
        let messages = lines.len() - 2;
        *lines.last_mut().unwrap() = format!(r#"{{"type":"end","messages":{messages},"bytes":0}}"#);
        let hub = hub(&lines);
        assert_eq!(hub.summary().services, 28 + 2);
        let descriptor = wire::WorldData {
            world_id: Some(protocol::wire_world_id(3)),
            world: b"\x04zq".to_vec().into(),
            ..Default::default()
        };
        let world = crate::world::adventure2_entry(hub.adventure(descriptor, &[[0, 0]]), drowned);
        let mut at = entry(OWN + 1);
        at.weekday = Some(2);
        at.welcome = drowned.entry.welcome;
        at.notices_last = true;
        let loaded = world.player_loaded_messages(&at);
        let services: Vec<wire::WorldServiceState> = (loaded.iter())
            .filter_map(|message| wire::WorldServiceState::from_raw(message).ok())
            .collect();
        let names: Vec<Option<String>> = services.iter().map(|s| s.service_name.clone()).collect();
        let mut expected = drowned.entry.services.clone();
        assert_eq!(expected.len(), 27);
        expected.extend(["exampleservice", "respawnzq"].map(|name| Some(name.to_owned())));
        assert_eq!(names, expected);
        let component = |name: &str, wire: u64| {
            let service = services
                .iter()
                .find(|s| s.service_name.as_deref() == Some(name));
            let view = EntityView::parse(&service.unwrap().entity).unwrap();
            view.component(wire)
                .map(|component| component.body().to_vec())
        };
        assert_eq!(
            component("portalservice", 0xAC),
            Some(station::portals_entry(&[]))
        );
        let tags = component("worldnpctags", 0x3FE).expect("the tags' 0x3FE");
        let needle = b"constellation_dragon_fragment";
        assert!(tags.windows(needle.len()).any(|window| window == needle));
        // No Welcome screen, and the notices after the own line.
        let names: Vec<String> = (loaded.iter())
            .filter_map(|message| wire::WorldNetEvent::from_raw(message).ok())
            .map(|event| event.event_name)
            .collect();
        assert!(
            !names.iter().any(|name| name == "OnLoginBonus"),
            "{names:?}"
        );
        let at_type = |messages: &[RawMessage], type_id| {
            (messages.iter())
                .position(|message| message.type_id == type_id)
                .unwrap()
        };
        let own = at_type(&loaded, wire::WorldLocalPlayerLoaded::TYPE_ID);
        assert!(at_type(&loaded, wire::WorldLocalizedNotice::TYPE_ID) > own);
        // On a level switch, the notices first, as the hub's entry sends them.
        at.notices_last = false;
        let switched = world.player_loaded_messages(&at);
        assert_eq!(switched[0].type_id, wire::WorldLocalizedNotice::TYPE_ID);
        assert!(
            at_type(&switched, wire::WorldPermissionState::TYPE_ID)
                < at_type(&switched, wire::WorldLocalPlayerLoaded::TYPE_ID)
        );
    }

    /// Two players enter a world 100 s apart, 5 s and 105 s after it began: each entry tells the
    /// world's own age, in `WORLD_DATA`'s f9 and in `WORLD_004DBA16` between the own privilege
    /// event and the first service, with the day and hour of the official formula.
    #[test]
    fn every_entry_tells_the_worlds_age_in_its_world_data_and_before_the_services() {
        use crate::protocol::{WORLD_DEFINITION_CLASS, WorldTime};
        use crate::world::actions::WorldClock;
        use libretrv_entity::{ObjectBuilder, ObjectView};
        let hub = hub(&rich_lines(&[]));
        let world = protocol::wire_world_id(3);
        let mut definition = ObjectBuilder::new(WORLD_DEFINITION_CLASS).unwrap();
        definition.set(0, Val::I64(world)).unwrap();
        let descriptor = wire::WorldData {
            world_id: Some(world),
            world: definition.encode().into(),
            ..Default::default()
        };
        let adventure = hub.adventure(descriptor, &[[0, 0]]);
        let born = std::time::Instant::now();
        let clock = WorldClock::new(born);
        for (player, seconds) in [(OWN + 1, 5.0), (OWN + 2, 105.0)] {
            let mut at = entry(player);
            let time = clock.time_at(born + std::time::Duration::from_secs_f64(seconds));
            at.world_time = Some(time);
            assert!((time.age - seconds).abs() < 1e-6);
            let wanted = WorldTime { age: seconds };
            let data = adventure.world_data_messages(&at);
            let descriptor = wire::WorldData::from_raw(&data[0]).unwrap();
            let view = ObjectView::parse(WORLD_DEFINITION_CLASS, &descriptor.world).unwrap();
            assert_eq!(view.get(0, 0), Some(Val::I64(world)));
            let Some(Val::Obj(f9)) = view.get(0, 9) else {
                panic!("no clock in the world data");
            };
            assert_eq!(f9.get(0, 0), Some(&Val::F64(time.age)));
            assert_eq!(f9.get(0, 1), Some(&Val::F64(480.0)));
            assert_eq!(f9.get(0, 2), Some(&Val::Int(i64::from(wanted.day()))));
            let hour = match f9.get(0, 3) {
                Some(Val::F64(hour)) => *hour,
                other => panic!("{other:?}"),
            };
            assert!((hour - wanted.hour()).abs() < 1e-6, "{hour}");
            let loaded = adventure.player_loaded_messages(&at);
            let kinds = types(&loaded);
            let told = (kinds.iter())
                .position(|kind| *kind == wire::World004dba16::TYPE_ID)
                .expect("the world's clock");
            assert_eq!(kinds[told - 1], wire::WorldNetEvent::TYPE_ID);
            let privilege = wire::WorldNetEvent::from_raw(&loaded[told - 1]).unwrap();
            assert_eq!(privilege.event_name, "SetEffectivePrivilegeLevel");
            assert_eq!(kinds[told + 1], wire::WorldServiceState::TYPE_ID);
            let message = wire::World004dba16::from_raw(&loaded[told]).unwrap();
            assert_eq!(message.unknown_0, Some(world));
            let inner = message.unknown_1.unwrap();
            assert_eq!(inner.unknown_0.map(|age| age.to_f64()), Some(time.age));
            assert_eq!(inner.unknown_1.map(|day| day.to_f32()), Some(480.0));
            assert_eq!(inner.unknown_2.unwrap_or(0), wanted.day());
            let hour = inner.unknown_3.map(|hour| hour.to_f64()).unwrap();
            assert!((hour - wanted.hour()).abs() < 1e-6, "{hour}");
        }
        // Rendered outside a world host, the entry has no clock to tell.
        let bare = adventure.player_loaded_messages(&entry(OWN + 3));
        assert!(!types(&bare).contains(&wire::World004dba16::TYPE_ID));
    }

    #[test]
    fn a_message_that_does_not_read_typed_goes_out_as_captured() {
        // A spawn whose id is on wire 2 (a struct writes it on wire 3), a service without an id,
        // a notice that is not text, a second permission state, and a permission state's
        // substitution its struct has no field for.
        let spawn = message(
            wire::WorldSpawnEntity::TYPE_ID,
            vec![
                RawField::new(0, RawValue::Zigzag(7_010)),
                RawField::bytes(1, blob(0x4e, 7_010, b"\x1e")),
            ],
        );
        let nameless = message(
            wire::WorldServiceState::TYPE_ID,
            vec![RawField::bytes(1, blob(0x36, 3, b"\x1e"))],
        );
        let garbled = message(
            wire::WorldLocalizedNotice::TYPE_ID,
            vec![
                RawField::text(0, "en"),
                RawField::bytes(1, vec![0xff, 0xfe]),
                RawField::text(2, "x"),
            ],
        );
        let second = message(
            wire::WorldPermissionState::TYPE_ID,
            vec![RawField::uint(0, ACCOUNT)],
        );
        let extra = [
            line("player_loaded", &spawn, ""),
            line("player_loaded", &nameless, ""),
            line("player_loaded", &garbled, ""),
            line("player_loaded", &second, r#"{"field":0,"kind":"account"}"#),
        ];
        let hub = hub(&rich_lines(&extra));
        let summary = hub.summary();
        assert_eq!(
            (summary.spawns, summary.services, summary.notices),
            (3, 3, 2)
        );
        assert_eq!((summary.captured, summary.untyped), (9, 4));
        // They go out as the file holds them, with trvd's values in, where they were.
        let file = read(&rich_lines(&extra));
        let at = entry(OWN + 1);
        let ids = Ids::new(OWN, file.entities(), &at);
        let loaded = hub.player_loaded_messages(&at);
        for (index, captured) in file.phases()[PLAYER_LOADED][7..11].iter().enumerate() {
            assert_eq!(loaded[7 + index], captured.render(&ids), "{index}");
        }
        assert_eq!(
            wire::WorldPermissionState::from_raw(&loaded[10])
                .unwrap()
                .account_id,
            Some(SOCIAL)
        );
    }

    #[test]
    fn the_own_line_must_read_typed() {
        // A repeat of field 0, and a substitution the struct has no field for.
        for (fields, subst) in [
            (
                vec![RawField::uint(0, OWN), RawField::uint(0, OWN)],
                r#"{"field":0,"kind":"entity"}"#,
            ),
            (
                vec![RawField::uint(0, OWN)],
                r#"{"field":0,"kind":"entity"},{"field":0,"kind":"world"}"#,
            ),
        ] {
            let loaded = message(wire::WorldLocalPlayerLoaded::TYPE_ID, fields);
            let mut lines = rich_lines(&[]);
            let at = lines.len() - 3;
            let mut own = line("player_loaded", &loaded, subst);
            own.pop();
            own.push_str(r#","own_entity":"built"}"#);
            lines[at] = own;
            let error = HubEntry::new(&read(&lines), Arc::new(PlayerBuilder::synthetic()), None)
                .unwrap_err();
            assert_eq!(error, HubEntryError::OwnLine);
            assert!(error.to_string().contains("exe-103-457"), "{error}");
        }
    }

    #[test]
    fn a_whole_profile_and_an_unknown_starter_are_refused() {
        let mut lines = rich_lines(&[]);
        lines[0] = lines[0]
            .replace("trv-world-entry/2", "trv-world-entry/1")
            .replace(r#""own_entity_source":"built","#, "");
        let at = lines.len() - 3;
        lines[at] = lines[at].replace(r#","own_entity":"built""#, "");
        let players = Arc::new(PlayerBuilder::synthetic());
        assert_eq!(
            HubEntry::new(&read(&lines), Arc::clone(&players), Some(0)).unwrap_err(),
            HubEntryError::NotShared
        );
        assert_eq!(
            HubEntry::new(&read(&rich_lines(&[])), players, Some(18)).unwrap_err(),
            HubEntryError::UnknownStarter(18)
        );
    }

    #[test]
    fn the_synthetic_entry_serves_built_players_without_an_install() {
        // Every class available without a starter class, owned with one.
        let open = HubEntry::synthetic(None).unwrap();
        let owned = HubEntry::synthetic(Some(6)).unwrap();
        assert_eq!(
            (open.starter_class(), owned.starter_class()),
            (None, Some(6))
        );
        assert_eq!(
            HubEntry::synthetic(Some(18)).unwrap_err(),
            HubEntryError::UnknownStarter(18)
        );
        assert_eq!(open.player_health(), 1000.0);
        assert_eq!(open.highest_entity_id(), SYNTHETIC_OWN);
        assert_eq!(open.embedded_entities(), open.players().max_embedded());
        // Its WORLD_DATA has no world object: it goes out as captured.
        assert_eq!(
            (open.summary().descriptor, open.summary().untyped),
            (false, 1)
        );

        // The entry: the empty WORLD_MAP_DATA, WORLD_DATA with trvd's world id, and the own
        // WORLD_LOCAL_PLAYER_LOADED carrying the player's built entity under trvd's id.
        let at = EntryContext::new(
            3,
            "hub",
            WorldKind::Hub,
            7,
            900_000_000_000_077,
            4_300,
            [63, 85, 64],
        );
        let ids: Vec<u64> = (5_000..5_000 + open.embedded_entities() as u64).collect();
        let filled = at
            .clone()
            .with_profile(PlayerProfile::new("Zq", 9, [63.5, 85.0, 64.5]), ids);
        assert_eq!(
            open.map_data_messages(&filled),
            [RawMessage::empty(wire::WorldMapData::TYPE_ID)]
        );
        assert!(open.map_columns().is_empty());
        let data = open.world_data_messages(&filled);
        assert_eq!(data.len(), 1);
        assert_eq!(
            data[0].field(0).and_then(|field| field.value.as_int()),
            Some(i128::from(filled.wire_world_id))
        );
        let loaded = open.player_loaded_messages(&filled);
        // It and the respawn gate open after it.
        assert_eq!(loaded.len(), 2);
        assert_eq!(crate::reading::parse_respawn_gate(&loaded[1]), Some(true));
        let own = wire::WorldLocalPlayerLoaded::from_raw(&loaded[0]).unwrap();
        assert_eq!(own.entity_id, 4_300);
        let own = own.own_entity.unwrap().bytes;
        assert_eq!(libretrv_entity::rules::check_own_player(&own), []);
        assert_eq!(EntityView::parse(&own).unwrap().id(), 4_300);
        let class = |hub: &HubEntry, at: &EntryContext| {
            let loaded = hub.player_loaded_messages(at);
            let own = wire::WorldLocalPlayerLoaded::from_raw(&loaded[0]).unwrap();
            let own = own.own_entity.unwrap().bytes;
            EntityView::parse(&own)
                .unwrap()
                .component(0x14)
                .unwrap()
                .field(2)
        };
        assert_eq!(class(&open, &filled), Some(Val::Int(9)));
        // An entry trvd did not fill in: the starter class, without one the builder's first.
        assert_eq!(class(&owned, &at), Some(Val::Int(6)));
        assert_eq!(class(&open, &at), Some(Val::Int(0)));
    }

    #[test]
    fn the_entry_gives_the_others_what_the_builder_builds() {
        let hub = HubEntry::synthetic(Some(0)).unwrap();
        let profile = PlayerProfile::new("Zq Player", 0, [63.5, 91.0, 64.5])
            .facing(1.0)
            .with_health(Some(617.25));
        let ids = OwnIds {
            entity: 77,
            embedded: vec![300, 301, 302, 303, 304, 305],
        };
        let players = hub.players();
        let blob = hub.others_entity(&profile, &ids, 7).unwrap();
        assert_eq!(blob, players.others_entity(&profile, &ids, 7).unwrap());
        assert_eq!(
            hub.class_change_components(&profile, &ids).unwrap(),
            players.class_change_components(&profile, &ids).unwrap()
        );
        assert_eq!(
            hub.class_switch(&profile, &ids).unwrap(),
            players.class_switch(&profile, &ids).unwrap()
        );
        assert_eq!(
            hub.equipment(&profile, Some(201)),
            players.equipment_body(&profile, Some(201)).ok()
        );
        assert_eq!(
            hub.starter_items(),
            players.starter_items(hub.starter_class())
        );
        // The others' entity carries the social id the own entity got at the entry: the local
        // account id of the entry context.
        let at = EntryContext::new(3, "hub", WorldKind::Hub, 7, GLYPH, 77, [63, 91, 64])
            .with_profile(profile, ids.embedded);
        let loaded = hub.player_loaded_messages(&at);
        let own_blob = wire::WorldLocalPlayerLoaded::from_raw(&loaded[0])
            .unwrap()
            .own_entity
            .unwrap()
            .bytes;
        let own = EntityView::parse(&own_blob).unwrap();
        let others = EntityView::parse(&blob).unwrap();
        let social = |entity: &EntityView<'_>| entity.component(0x00).unwrap().get(1, 3);
        assert_eq!(social(&own), Some(Val::I64(7)));
        assert_eq!(social(&others), social(&own));
    }

    #[test]
    fn spawns_outside_the_kept_columns_are_left_out() {
        let hub = hub(&rich_lines(&[]));
        let spawns = |entry: &HubEntry| -> Vec<u64> {
            entry
                .world_data_messages(&self::entry(77))
                .iter()
                .filter(|m| m.type_id == wire::WorldSpawnEntity::TYPE_ID)
                .filter_map(|m| wire::WorldSpawnEntity::from_raw(m).ok()?.entity_id)
                .collect()
        };
        let all = spawns(&hub);
        assert_eq!(all.len(), 3);
        // The NPC stands in the column at (48, 0), the pet names no cell (0, 0), the third in the
        // negative cell's column (-32, -16).
        let (kept, left_out) =
            hub.without_spawns_outside(|origin| origin != [-32, -16], |_| false, |at| at);
        assert_eq!(left_out, 1);
        assert_eq!(spawns(&kept), all[..2]);
        let (none, left_out) = hub.without_spawns_outside(|_| false, |_| false, |at| at);
        assert_eq!(left_out, 3);
        assert!(spawns(&none).is_empty());
        // Nothing else changes, and the entry it came from keeps them all.
        let others = |entry: &HubEntry| -> Vec<u32> {
            entry
                .world_data_messages(&self::entry(77))
                .iter()
                .map(|m| m.type_id)
                .filter(|&id| id != wire::WorldSpawnEntity::TYPE_ID)
                .collect()
        };
        assert_eq!(others(&none), others(&hub));
        assert_eq!(
            none.player_loaded_messages(&self::entry(77)),
            hub.player_loaded_messages(&self::entry(77))
        );
        assert_eq!(spawns(&hub), all);
    }

    #[test]
    fn debug_describes_the_entry_by_counts() {
        let hub = hub(&rich_lines(&[]));
        let text = format!("{hub:?} {:?}", hub.services().collect::<Vec<_>>());
        for hidden in ["exampleservice", "respawnzq", "$Hub", "ZqKey"] {
            assert!(!text.contains(hidden), "{text}");
        }
        assert!(text.contains("services: 3"), "{text}");
    }

    /// The golden thread's hub NPCs: an entry holding Qubesly 01 and 03 gets a form-A spawn of each
    /// other listed prefab, Qubesly 04 among them, under ids above the file's, sent with the world
    /// data; its own Qubesly 01 and 03 are left alone, so the burst holds each listed place once.
    /// Qubesly 04 brings 03's components but his requirements and quest marker, with his own path,
    /// place, brain home and dialogue keys. An entry with none of them gets none.
    #[test]
    fn the_hub_spawns_each_golden_thread_npc_it_lacks_once() {
        let npcs = &libretrv_world::golden_thread::ThreadData::builtin().hub_npcs;
        assert_eq!(
            HubEntry::synthetic(None)
                .unwrap()
                .with_npcs(npcs, as_placed)
                .1,
            0
        );
        let first = "npc/hub/qubesly_scriptable_01";
        let mut own = libretrv_entity::Body::new(0x00).unwrap();
        own.set_in(0, 0, Val::Str(first.into())).unwrap();
        let mut held = libretrv_entity::EntityBuilder::new(0x58, 45);
        held.push(&own);
        let spawn = wire::WorldSpawnEntity {
            entity_id: Some(45),
            entity: held.assemble().into(),
            ..wire::WorldSpawnEntity::default()
        };
        let third = "npc/hub/qubesly_scriptable_03";
        let core = |path: &str| {
            let rest = [
                0x16, 0, 0, 0, 0xE0, 0xFF, 0xFF, 0xEF, 0x47, 0x20, 0x04, 0x1E, 0x10, 0, 0x1E,
            ];
            [&[0x08, path.len() as u8][..], path.as_bytes(), &rest].concat()
        };
        let state = |wire: u64| libretrv_entity::Body::new(wire).unwrap().encode();
        let mut brain = libretrv_entity::Body::new(wires::AI).unwrap();
        (brain.set(3, Val::F32(4.0)).unwrap())
            .set(15, Val::Ints(vec![60, 86, 72]))
            .unwrap()
            .set(26, Val::F32(std::f32::consts::PI))
            .unwrap();
        let dialogue = |path: &str| {
            [
                &[0x08, 0x2A][..],
                b"tutorial_npc_",
                path.as_bytes(),
                b"_text_01",
                &[0x1E],
            ]
            .concat()
        };
        let mut sibling = libretrv_entity::EntityBuilder::new(0x58, 46);
        (sibling.push_raw(0, core(third)))
            .push_raw(
                0x2E,
                crate::protocol::transform_component([60.5, 86.001, 72.5], None, None),
            )
            .push_raw(0x16, state(0x16))
            .push_raw(wires::AI, brain.encode())
            .push_raw(BRAIN_STATES, dialogue("qubesly_scriptable_03"))
            .push_raw(
                INTERACTION_REQUIREMENT_COMPONENT,
                state(INTERACTION_REQUIREMENT_COMPONENT),
            )
            .push_raw(QUEST_MARKER, state(QUEST_MARKER))
            .push_raw(0x30C, state(0x30C));
        let sibling = wire::WorldSpawnEntity {
            entity_id: Some(46),
            entity: sibling.assemble().into(),
            ..wire::WorldSpawnEntity::default()
        };
        let activation = |path: &str| {
            let mut run = libretrv_entity::UpdateBuilder::new();
            (run.push_raw(wires::LOCOMOTION, state(wires::LOCOMOTION)))
                .push_raw(0x26, state(0x26))
                .push_raw(BRAIN_STATES, dialogue(path));
            run.bytes()
        };
        let mut sibling_active = libretrv_entity::UpdateBuilder::new();
        (sibling_active.push_raw(wires::LOCOMOTION, state(wires::LOCOMOTION)))
            .push_raw(0x26, state(0x26))
            .push_raw(BRAIN_STATES, dialogue("qubesly_scriptable_03"))
            .push_raw(
                wires::TRANSFORM,
                crate::protocol::transform_component([60.5, 87.0, 72.5], None, None),
            );
        let moved = crate::protocol::entity_update(46, &[sibling_active.bytes()]);
        let hub = HubEntry::synthetic(None)
            .unwrap()
            .with_spawn(spawn)
            .with_spawn(sibling)
            .with_sent(moved);
        let highest = hub.highest_entity_id();
        let (with, added) = hub.with_npcs(npcs, as_placed);
        assert_eq!(added, npcs.len() - 2);
        let prefabs: Vec<String> = with.spawn_burst().filter_map(spawn_prefab).collect();
        for npc in npcs {
            let listed = npcs.iter().filter(|of| of.prefab == npc.prefab).count();
            let spawned = prefabs.iter().filter(|of| **of == npc.prefab).count();
            assert_eq!(spawned, listed, "{}", npc.prefab);
        }
        assert_eq!(with.highest_entity_id(), highest + added as u64);
        let fourth = "npc/hub/qubesly_scriptable_04";
        let sent = with.world_data_messages(&entry(77));
        let at = sent.iter().position(|message| {
            let spawn = wire::WorldSpawnEntity::from_raw(message);
            spawn.is_ok_and(|spawn| spawn.asset_path.as_deref() == Some(fourth))
        });
        let at = at.expect("Qubesly 04 sent with the world data");
        let spawned = wire::WorldSpawnEntity::from_raw(&sent[at]).unwrap();
        let id = spawned.entity_id.unwrap();
        assert!(id > highest);
        // Its sibling's activation follows, its own, without the sibling's place.
        let active = crate::protocol::entity_update(id, &[activation("qubesly_scriptable_04")]);
        assert_eq!(sent.get(at + 1), Some(&active));
        let row = npcs.iter().find(|npc| npc.prefab == fourth).unwrap();
        assert_eq!(spawn_position(&spawned), Some(row.at));
        let overrides = spawn_components(&spawned);
        let held: Vec<u64> = overrides.iter().map(ComponentView::wire).collect();
        assert_eq!(held, [0, 0x2E, 0x16, wires::AI, BRAIN_STATES, 0x30C]);
        assert_eq!(overrides[0].body(), core(fourth));
        assert_eq!(overrides[2].body(), state(0x16));
        let home = &overrides[3];
        assert_eq!(home.get(0, 3), Some(Val::F32(4.0)));
        let [x, y, z] = row.at.map(|v| v.floor() as i64);
        assert_eq!(home.get(0, 15), Some(Val::Ints(vec![x, y - 1, z])));
        assert_eq!(home.get(0, 26), Some(Val::F32(row.yaw)));
        assert_eq!(overrides[4].body(), dialogue("qubesly_scriptable_04"));
    }

    /// On the plaza a featured-biome prop keeps its place by the Title Registrar, which the
    /// blueprint's marker moves and turns: a prop 3 blocks along +x of it, the registrar turned a
    /// quarter (−90°, [`crate::protocol::placed_object_yaw`]), stands 3 blocks along +z of the
    /// marker, on the floor, turned with it.
    #[test]
    fn the_biome_props_follow_the_title_registrar_onto_its_marker() {
        let placed = |id: u64, prefab: &str, at: [f32; 3]| {
            let transform = crate::protocol::transform_component(at, None, Some(0.0));
            let message = crate::protocol::object_spawn(id, prefab, transform, at);
            wire::WorldSpawnEntity::from_raw(&message).unwrap()
        };
        let hub = HubEntry::synthetic(None).unwrap();
        let hub = hub.with_spawn(placed(901, TITLE_REGISTRAR, [46.5, 83.0, 34.5]));
        let prop = "placeable/hub/biome_rotation_neon_interactive";
        let hub = hub.with_spawn(placed(902, prop, [49.5, 83.0, 34.5]));
        let marker = libretrv_world::ObjectSpec {
            path: TITLE_REGISTRAR.to_owned(),
            cell: libretrv_world::BlockPos::new(86, 84, 61),
            rotation: 1,
        };
        let stands = |[_, y, _]: [i32; 3]| y == 84;
        let (on, placement) = hub.on_plaza(&[marker], |_, _| true, stands, 83, |_| true);
        assert_eq!((placement.on_markers, placement.on_floor), (1, 1));
        let stood = |prefab: &str| {
            let spawn = on
                .spawn_burst()
                .find(|spawn| spawn_prefab(spawn).as_deref() == Some(prefab));
            let spawn = spawn.unwrap();
            (spawn_position(spawn).unwrap(), spawn_yaw(spawn).unwrap())
        };
        let quarter = crate::protocol::placed_object_yaw(1);
        let (registrar, turned) = stood(TITLE_REGISTRAR);
        assert_eq!(registrar, [86.5, 84.0, 61.5]);
        let (at, yaw) = stood(prop);
        assert_eq!(at, [86.5, 84.0, 64.5]);
        assert!(
            (yaw - turned).abs() < 1e-4 && (yaw - quarter).abs() < 1e-4,
            "{yaw}"
        );
    }

    /// A stand-in's form-A spawn is sent with its interaction requirement (0x1DE) holding no
    /// condition, its other components as they came; another prefab's is left as it is.
    #[test]
    fn a_stand_ins_spawn_holds_no_interaction_requirement() {
        const STAND_IN: &str = "npc/hub/qubesly_scriptable_01";
        const OTHER: &str = "npc/hub/qubesly_scriptable_02";
        let mut gate = Body::new(INTERACTION_REQUIREMENT_COMPONENT).unwrap();
        gate.set(2, Val::Bool(true)).unwrap();
        let core = vec![0x1e];
        let mut run = libretrv_entity::UpdateBuilder::new();
        run.push_raw(0, core.clone())
            .push_raw(INTERACTION_REQUIREMENT_COMPONENT, gate.encode());
        let spawned = |id, prefab| crate::protocol::object_spawn(id, prefab, run.bytes(), [1.0; 3]);
        let entry = HubEntry::synthetic(None).unwrap();
        let entry =
            (entry.with_first_spawn(&spawned(40, STAND_IN))).with_first_spawn(&spawned(41, OTHER));
        let (open, opened) = entry.with_requirements_open(STAND_IN);
        assert_eq!(opened, 1);
        let bodies = |entry: &HubEntry, prefab: &str| -> Vec<(u64, Vec<u8>)> {
            let spawn = (entry.spawn_burst())
                .find(|spawn| spawn_prefab(spawn).as_deref() == Some(prefab))
                .unwrap();
            let views = spawn_components(spawn);
            views
                .iter()
                .map(|view| (view.wire(), view.body().to_vec()))
                .collect()
        };
        let mut none = Body::new(INTERACTION_REQUIREMENT_COMPONENT).unwrap();
        none.set(0, Val::List(Vec::new())).unwrap();
        none.set(1, Val::List(Vec::new())).unwrap();
        let held = [
            (0, core),
            (INTERACTION_REQUIREMENT_COMPONENT, none.encode()),
        ];
        assert_eq!(bodies(&open, STAND_IN), held);
        assert_eq!(bodies(&open, OTHER), bodies(&entry, OTHER));
    }
}

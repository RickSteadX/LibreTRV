//! The world change: a player goes from its world to another, as the official server moved S1's
//! player through a hub portal (docs/research/w1-world-change-and-atlas.md; docs/flows.md section
//! 7).
//!
//! What asks for one:
//!
//! - the atlas, on the AS: `SD_ATLAS_JOIN` for an adventure world of a tier, the Shadow
//!   Tower's lobby or the Sky Realm (its item's id, which names it in trvd's atlas, in field 0),
//!   `SD_JOIN_WORLD {0: 2}` for the hub and `SD_JOIN_WORLD {0: 2, 5: 1}` for the geode hub
//!   (OBSERVED, the 2026-11 sweep), which trvd serves with `world.geode_hub` only
//!   ([`atlas_destination`], [`join_destination`]);
//! - in a world other than the hub, the game menu's hub entry (`AssignToHubWorld`) and the
//!   recall (`ability_homeworld`) once it has channelled, both to the hub;
//! - an admin's `trvctl world tp`;
//! - a placed portal's interaction (`BeginOrQueueInteraction` naming it, which the client sends
//!   with its checks passed, FACT `FUN_1408cc970`), where its 0x134 leads to a world trvd serves
//!   ([`portal_destination`]): the world host asks for it ([`Trip`], [`serve_trips`]);
//! - the hub's coin game portal while its challenge runs: a game's world, the open one whose
//!   lobby has a seat for the run, else one made now ([`serve_minigame`]), gone once its players
//!   have ([`end_idle_minigames`]);
//! - the hub's PvP portal while an admin's match takes players ([`open_pvp`]): the match's world
//!   while its lobby has a seat ([`seat_in_match`]); its end sends its players, puppets too, to
//!   the hub;
//! - the club window's ENTER CLUB, on the AS: `SD_JOIN_WORLD {0: 4, 2: the club's world}` (FACT
//!   `FUN_14030c970`), into the club's own world, served on its first entry ([`serve_club`]) and
//!   unloaded once it has had nobody in it for data/clubs.yaml's `world.linger_s`
//!   ([`end_idle_club_worlds`]): anyone the club did not block enters it, a visitor when it
//!   holds no place in the club; a vault club's members alone enter its world; neither past its
//!   room; admins always ([`crate::clubs::admits`]). A blocked player is refused
//!   `WORLD_BLOCKED`, a full world `WORLD_FULL`, anyone else `WORLD_NOT_FOUND`.
//!
//! - the Delves' desk (`crate::delves`): a delve's world made for its order ([`serve_delve`]), its
//!   members taken in while it is open ([`Destination::Delve`]), the way out 161-226 ms after the
//!   ask (OBSERVED), the world gone once its players have ([`end_idle_delves`]).
//!
//! [`change_world`] lets a tier's, the lobby's or the Sky Realm's join through only when the
//! player's power rank and, from level 13, its Light reach its level's
//! ([`libretrv_world::Registry::tier_admission`]),
//! then moves the session's next
//! world login there ([`crate::sessions::Registry::change_world`]); a change that cannot be carried
//! out is refused with `NM_WORLD_INFO {0: code}`, the player left where it is.
//!
//! The geode hub is one shared world, made on its first visit from `world.geode_hub`'s captured
//! entry and columns and kept, as the lobby is ([`serve_geode`]): it never expires nor stops
//! idle (ours; the official one was 31 minutes old at the sweep's visit, OBSERVED), and it has
//! no level gate (OBSERVED: a player of about level 8 joined). Its entry's hub portal leads to the
//! hub ([`portal_destination`]).
//!
//! With `world.lifetime`, a hub, an adventure world or the Sky Realm expires
//! that long after its making ([`libretrv_world::world_expired`]). No newcomer goes there: the next
//! visit of its tier (or of the Sky Realm, OBSERVED a world made for the join, its clock 1.45 s at
//! the player's `WORLD_DATA`) makes a fresh world with a new seed, and the next login or way home a fresh
//! hub ([`live_hub`]), each keeping the expired one's PvP and protection switches and its protected
//! areas. Its players stay until they leave, and it waits for those on their way; then it goes
//! with its rows and its port ([`watch_worlds`]). The Shadow Tower's lobby and runs do not expire.
//!
//! With `world.idle_stop`, an adventure world, the Sky Realm or the lobby that no session has
//! been in or on its way to for that long stops, its thread and port freed
//! ([`end_idle_worlds`]), when it can come back as it was and, the lobby, no station of it stands
//! open on a run: the next visit within its lifetime loads it again from its rows and its
//! keepsake (`libretrv_world::Registry::stop_idle`). What
//! names such a world by its id (an admin's `world tp`, its world commands, a puppet's world, a
//! `world assign`ed login) serves it again the same way, as it serves a club's world
//! ([`serve_named`]).

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{ParseLimits, RawField};
use libretrv_content::tables::{
    ADVENTURE_PORTAL, GEODE_HUB, HUB_PORTAL, PlacedPortal, SKY_PORTAL, TUTORIAL_PORTAL,
};
use libretrv_store::{AccountId, Store, WorldId, WorldKind};
use libretrv_world::clubs::ClubId;
use libretrv_world::pads::Pads;
use libretrv_world::worlds::{TierRefusal, WorldKey, ZoneLevel};
use libretrv_world::{Overflow, WorldError};
use tokio::sync::mpsc::UnboundedReceiver;
use tracing::{info, warn};

use crate::protocol::{self, WORLD_INFO_AFTER_TRANSFER};
use crate::server::Shared;
use crate::sessions::{Assignment, ChangeRefusal, Session};
use crate::world::Instance;
use crate::world::host::geode::travel::CaveTrip;
use crate::world::host::{HostedWorld, WorldHost};

/// How often trvd looks for a run's world whose players have all gone (ours).
const RUN_CHECK: Duration = Duration::from_secs(1);

/// Where a world change goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Destination {
    /// The hub.
    Hub,
    /// The adventure world of a tier, made on its first visit.
    Tier(ZoneLevel),
    /// A world named by its id (an admin's `world.tp`), served on demand when trvd serves it so
    /// ([`serve_named`]).
    World(WorldId),
    /// The Shadow Tower's lobby, made on its first visit.
    Lobby,
    /// A run's world ([`serve_run`]).
    Run(WorldId),
    /// A club's world, served on its first entry ([`serve_club`]).
    Club(ClubId),
    /// The Sky Realm, the Radiant Ruins, made on its first visit ([`serve_sky`]).
    SkyRealm,
    /// An adventure2 world of a level, made on its first visit ([`serve_adventure2`]): only the
    /// Shores of the Everdark yet.
    Adventure2(WorldKey, ZoneLevel),
    /// The geode hub, made on its first visit and kept ([`serve_geode`]).
    GeodeHub,
    /// The coin game of the hub's run ([`serve_minigame`]).
    Minigame,
    /// The PvP match of a world, while its lobby has a seat ([`seat_in_match`]).
    Pvp(WorldId),
    /// A private PvP match of the mode at `mode` in data/minigames.yaml's `pvp.modes`, opened now
    /// for the player and `with`, its queue's other player ([`private_match`]); only a world
    /// host's trip asks for it.
    Private { mode: u8, with: AccountId },
    /// A tutorial world with room, made when there is none ([`serve_tutorial`]).
    Tutorial,
    /// A delve's world, for its members while it is open ([`seat_in_delve`]); the desk makes it
    /// ([`serve_delve`], `crate::delves`).
    Delve(WorldId),
    /// A cave's world through its portal in the geode hub (or an admin's `/cave`): the newest open
    /// one with room, else one made now ([`serve_cave`]).
    Cave(CaveTrip),
    /// The geode hub after a death in a cave, its transfer the death's wait after
    /// (`crate::world::host::geode::exits`).
    CaveDeath,
}

/// `SD_ATLAS_JOIN` field 0: the chosen item's id, `portalmapitem` f2 (FACT, the atlas's builder
/// `FUN_14016c8a0`, w1 section 3.1), which names a tier in trvd's atlas
/// ([`crate::world::content::item_tier`]).
const ATLAS_ITEM: u32 = 0;

/// `SD_JOIN_WORLD` field 0: 2 for the atlas's hub items, 5 for its tutorial (FACT, w1 section 3.2).
const JOIN_KIND: u32 = 0;

/// `SD_JOIN_WORLD` field 0 of a hub item (FACT).
const JOIN_HUB: i128 = 2;

/// `SD_JOIN_WORLD` field 0 of the atlas's tutorial item (FACT, w1 section 3.2).
const JOIN_TUTORIAL: i128 = 5;

/// `SD_JOIN_WORLD` field 0 of the club window's ENTER CLUB (FACT `FUN_14030c970`).
const JOIN_CLUB: i128 = 4;

/// `SD_JOIN_WORLD` field 2: the world, on the wire, of a club join (FACT, as [`JOIN_CLUB`]).
const JOIN_WORLD: u32 = 2;

/// `SD_JOIN_WORLD` field 5: the item's portal data f28, 0 for the hub and 1 for the geode hub
/// (OBSERVED, a captured atlas; the geode hub's join, the 2026-11 sweep).
const JOIN_PORTAL: u32 = 5;

/// `SD_JOIN_WORLD` field 5 of the geode hub's item (OBSERVED, as [`JOIN_PORTAL`]).
const JOIN_GEODE_HUB: i128 = GEODE_HUB as i128;

/// The integer of field `num` among `fields`, if it is there and one.
fn int_field(fields: &[RawField], num: u32) -> Option<i128> {
    fields
        .iter()
        .find(|field| field.num == num)
        .and_then(|field| field.value.as_int())
}

/// Where an `SD_ATLAS_JOIN` of the inner fields `fields` goes: the adventure world of the tier
/// whose item of trvd's atlas it names, the lobby, the Sky Realm (its official item, OBSERVED
/// the join's f0 -46) or the adventure2 world of its item's node and level when that world is
/// among `served` (`world.everdark`, `world.drowned`, `world.skylands`;
/// [`crate::world::content::adventure2_item`]), or `None` for an id trvd's atlas does not hold
/// or serves no world of.
pub(crate) fn atlas_destination(fields: &[RawField], served: &[WorldKey]) -> Option<Destination> {
    let id = i64::try_from(int_field(fields, ATLAS_ITEM)?).ok()?;
    match id {
        crate::world::content::LOBBY_ITEM_ID => Some(Destination::Lobby),
        crate::world::content::SKY_ITEM_ID => Some(Destination::SkyRealm),
        _ => match crate::world::content::adventure2_item(id) {
            Some((key, level)) => served
                .contains(&key)
                .then_some(Destination::Adventure2(key, level)),
            None => crate::world::content::item_tier(id).map(Destination::Tier),
        },
    }
}

/// Where an `SD_JOIN_WORLD` of the inner fields `fields` goes: the hub for the atlas's hub item,
/// the geode hub for its item when trvd serves it (`served.geode`), a tutorial world for the
/// tutorial's item when trvd serves the tutorial (`served.tutorial`, `world.tutorial`), a club's
/// world for a club join naming a world `club_of` gives the club of (its id on the wire), `None`
/// for anything else.
pub(crate) fn join_destination(
    fields: &[RawField],
    served: Served,
    club_of: impl Fn(i64) -> Option<ClubId>,
) -> Option<Destination> {
    let geode_hub = served.geode;
    match int_field(fields, JOIN_KIND) {
        Some(JOIN_TUTORIAL) if served.tutorial => Some(Destination::Tutorial),
        Some(JOIN_HUB) => match int_field(fields, JOIN_PORTAL).unwrap_or(0) {
            0 => Some(Destination::Hub),
            JOIN_GEODE_HUB if geode_hub => Some(Destination::GeodeHub),
            _ => None,
        },
        Some(JOIN_CLUB) => {
            let world = i64::try_from(int_field(fields, JOIN_WORLD)?).ok()?;
            club_of(world).map(Destination::Club)
        }
        _ => None,
    }
}

/// Which of the worlds trvd may not serve an atlas join can go to ([`join_destination`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Served {
    /// The geode hub (`world.geode_hub`).
    pub(crate) geode: bool,
    /// The tutorial worlds (`world.tutorial`).
    pub(crate) tutorial: bool,
}

impl Served {
    /// What `shared` serves.
    pub(crate) fn of(shared: &Shared) -> Self {
        Self {
            geode: shared.geode_entry.is_some(),
            tutorial: shared.serves_tutorial(),
        }
    }
}

/// Where a portal of `portal`'s data leads (`libretrv_content::tables::portals`): a hub portal to
/// the hub, the geode hub's to the geode hub when trvd serves it (`geode_hub`; as the atlas's join
/// of it, [`join_destination`]); an adventure portal to trvd's world of its zone level (a bottle
/// world's too, ours: its 0x134's biome names no world trvd keeps apart); a type-14 portal by its
/// key (0x134 f3, OBSERVED `adventure2portal_flood` on the Drowned World's rank portals): the
/// adventure2 world whose file's portal key it is, at the portal's level, when that world is
/// among `served` and its file serves the level, else none; any other, the Radiant Ruins', to the
/// Sky Realm; the tutorial's (the Potion of Learning's) to a tutorial world, which
/// [`serve_tutorial`] refuses where trvd serves none. `None` for the others (return, featured,
/// club and specific-world portals), whose worlds trvd keeps no record of.
pub(crate) fn portal_destination(
    portal: &PlacedPortal,
    geode_hub: bool,
    served: &[WorldKey],
) -> Option<Destination> {
    let level = || ZoneLevel::new(u8::try_from(portal.level).ok()?);
    match portal.kind {
        HUB_PORTAL if portal.hub == GEODE_HUB => geode_hub.then_some(Destination::GeodeHub),
        HUB_PORTAL => Some(Destination::Hub),
        TUTORIAL_PORTAL => Some(Destination::Tutorial),
        ADVENTURE_PORTAL => level().map(Destination::Tier),
        SKY_PORTAL => {
            let named = portal.key.as_deref();
            let file = WorldKey::all().find(|key| Some(&*key.file().scenario.portal_key) == named);
            let Some(key) = file else {
                return Some(Destination::SkyRealm);
            };
            let level = level().filter(|&level| key.file().serves(level))?;
            served
                .contains(&key)
                .then_some(Destination::Adventure2(key, level))
        }
        _ => None,
    }
}

/// A world change a world host asks for: `account`'s player to `to` (a placed portal's use).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Trip {
    pub(crate) account: AccountId,
    pub(crate) to: Destination,
}

/// Carries out the world hosts' `trips` one at a time, each as [`change_world`] of the account's
/// session, until trvd shuts down; one whose player is in no world goes nowhere.
pub(crate) fn serve_trips(shared: &Arc<Shared>, mut trips: UnboundedReceiver<Trip>) {
    let served = Arc::clone(shared);
    shared.tracker.spawn(async move {
        loop {
            let trip = tokio::select! {
                () = served.shutdown.cancelled() => break,
                trip = trips.recv() => trip,
            };
            let Some(Trip { account, to }) = trip else {
                break;
            };
            // No PvP for a player in a delve queue, nor with one (`crate::delves::public`).
            let pvp = match to {
                Destination::Private { with, .. } => Some(Some(with)),
                Destination::Pvp(_) => Some(None),
                _ => None,
            };
            if pvp.is_some_and(|with| crate::delves::public::pvp_refused(&served, account, with)) {
                continue;
            }
            if let Destination::Private { mode, with } = to {
                private_match(&served, mode, [account, with]).await;
            } else if let Some(session) = served.registry.in_world(account) {
                info!(%account, ?to, "world change through a placed portal");
                let _ = change_world(&served, &session, to).await;
            } else if let Some(puppet) = served.puppets.of_account(account) {
                move_puppet(&served, puppet, account, to).await;
            }
        }
    });
}

/// `account`'s player into the delve `world` (its launch, `crate::delves`): a client's world
/// change, or a puppet's trip.
pub(crate) async fn into_delve(shared: &Arc<Shared>, account: AccountId, world: WorldId) {
    let to = Destination::Delve(world);
    if let Some(session) = shared.registry.in_world(account) {
        let _ = change_world(shared, &session, to).await;
    } else if let Some(puppet) = shared.puppets.of_account(account) {
        move_puppet(shared, puppet, account, to).await;
    }
}

/// Puppet `puppet`'s trip to `to`, `account` its player's, as its player's world change: to the
/// hub, a world by its id (a match's end sends its players home), a delve it may enter (its seat
/// checked as a client's, [`seat_in_delve`]) or an adventure2 world of a level (an atlas item's or
/// a placed rank portal's, served as a client's join serves it, no gate: ours); nowhere else.
pub(crate) async fn move_puppet(
    shared: &Arc<Shared>,
    puppet: u32,
    account: AccountId,
    to: Destination,
) {
    let world = match to {
        Destination::Hub => live_hub(shared).await.map(|hub| hub.world.id),
        Destination::World(world) | Destination::Pvp(world) => Some(world),
        Destination::Delve(world) => seat_in_delve(shared, account, world)
            .await
            .ok()
            .map(|instance| instance.world.id),
        Destination::Adventure2(key, level) => match served_adventure2(shared, key, level) {
            Some(instance) => Some(instance.world.id),
            None => (serve_adventure2(shared, key, level).await)
                .ok()
                .map(|instance| instance.world.id),
        },
        _ => None,
    };
    let Some(world) = world else {
        return;
    };
    match shared.puppets.relocate(shared, puppet, world).await {
        Ok(_) => info!(puppet, ?to, "a puppet's trip"),
        Err(error) => warn!(puppet, ?to, %error, "a puppet's trip failed"),
    }
}

/// `RequestSpecificWorld (int64 world)` of `session`'s player (FACT, on its own 0x2F0): a move to
/// the world `wire` names on the wire, nothing when it stands there. A club's world goes as the
/// club window's ENTER CLUB; a live adventure world or Sky Realm itself, past its tier's gate and
/// with room, as a join of a player there; a hub, the geode hub or the lobby as their joins. Any
/// other is refused `WORLD_NOT_FOUND`, or `WORLD_ACCESS_DENIED` for a world no request may enter
/// (a run, a game, a tutorial; ours).
pub(crate) async fn specific_world(shared: &Arc<Shared>, session: &Arc<Session>, wire: i64) {
    if protocol::wire_world_id(session.assignment().world.0) == wire {
        return;
    }
    match specific_destination(shared, session, wire).await {
        Ok(to) => {
            let _ = change_world(shared, session, to).await;
        }
        Err(code) => {
            info!(session = session.id, code, "a specific world refused");
            refuse(session, code);
        }
    }
}

/// Where [`specific_world`] goes, or its refusal's code.
async fn specific_destination(
    shared: &Arc<Shared>,
    session: &Session,
    wire: i64,
) -> Result<Destination, i32> {
    if let Some(club) = club_of_wire_world(shared, wire) {
        return Ok(Destination::Club(club));
    }
    let instance = (shared.worlds.all().into_iter())
        .find(|instance| instance.wire_world_id() == wire)
        .ok_or(protocol::WORLD_NOT_FOUND)?;
    let world = &instance.world;
    let gate = match world.kind {
        WorldKind::Hub => return Ok(Destination::Hub),
        WorldKind::GeodeHub => return Ok(Destination::GeodeHub),
        WorldKind::TowerLobby => return Ok(Destination::Lobby),
        // A world of a tier, or an adventure2 world of its level.
        WorldKind::Adventure => libretrv_world::worlds::TierWorld::of_row(world).map(|t| t.tier),
        WorldKind::SkyRealm => Some(libretrv_world::worlds::SKY_LEVEL),
        _ => None,
    };
    let gate = gate.ok_or(protocol::WORLD_ACCESS_DENIED)?;
    admit(shared, session, gate).await?;
    if full(shared, &instance) {
        return Err(protocol::WORLD_FULL);
    }
    Ok(Destination::World(world.id))
}

/// The live club whose world is `world` on the wire.
pub(crate) fn club_of_wire_world(shared: &Shared, world: i64) -> Option<ClubId> {
    let book = shared.clubs.read();
    let mut clubs = book.clubs();
    clubs
        .find(|club| protocol::wire_world_id(club.world.0) == world)
        .map(|club| club.id)
}

/// The `SD_JOIN_WORLD` kinds the telemetry names a join by; any other is `<unlisted>`.
const JOIN_KINDS: std::ops::RangeInclusive<i128> = 0..=31;

/// What the telemetry counts an atlas join trvd does not serve under (`crash_risk`): the item
/// an `SD_ATLAS_JOIN` (`atlas`) names when it is one of trvd's atlas, an `SD_JOIN_WORLD`'s
/// kind when it is a small one, else `<unlisted>`; never another value of the client's.
pub(crate) fn unserved_join(atlas: bool, fields: &[RawField]) -> String {
    let named = if atlas {
        int_field(fields, ATLAS_ITEM)
            .and_then(|id| i64::try_from(id).ok())
            .filter(|id| crate::world::content::atlas_item_ids().any(|item| item == *id))
            .map(|id| format!("atlas:{id}"))
    } else {
        int_field(fields, JOIN_KIND)
            .filter(|kind| JOIN_KINDS.contains(kind))
            .map(|kind| format!("join:{kind}"))
    };
    let what = if atlas { "atlas" } else { "join" };
    format!(
        "unserved_world/{}",
        named.unwrap_or_else(|| format!("{what}:<unlisted>"))
    )
}

/// Whether `session`'s player may enter the adventure world of `tier`
/// ([`libretrv_world::Registry::tier_admission`]); `Err` holds the refusal's code: the tier's
/// requirements not met, or access denied when the player is in no world.
async fn admit(shared: &Shared, session: &Session, tier: ZoneLevel) -> Result<(), i32> {
    let account = session.account.id;
    let admission = shared
        .host_of(account)
        .call_world(move |_, host| host.tier_admission(account, tier))
        .await
        .map_err(|gone| {
            warn!(%gone, "the world host is gone");
            protocol::WORLD_NOT_FOUND
        })?;
    admission.map_err(|refusal| {
        info!(session = session.id, %refusal, "the tier is locked to the player");
        shared.telemetry.refused(&refusal);
        match refusal {
            // `NM_WORLD_INFO` has no Light code (FACT): a short Light is the requirements' too.
            TierRefusal::PowerRank { .. } | TierRefusal::Light { .. } => {
                protocol::WORLD_REQUIREMENTS_NOT_MET
            }
            TierRefusal::NotInWorld => protocol::WORLD_ACCESS_DENIED,
        }
    })
}

/// The served instance of `world`.
fn served(shared: &Shared, world: WorldId) -> Option<Arc<Instance>> {
    shared
        .worlds
        .all()
        .into_iter()
        .find(|instance| instance.world.id == world)
}

/// The newest served adventure world of `tier`, unless it has expired.
fn served_tier(shared: &Shared, tier: ZoneLevel) -> Option<Arc<Instance>> {
    shared
        .worlds
        .all()
        .into_iter()
        .filter(|instance| instance.world.tier == Some(tier.get()) && !instance.world.overflow)
        .max_by_key(|instance| instance.world.id)
        .filter(|instance| {
            !libretrv_world::world_expired(&instance.world, shared.world_lifetime, unix_now())
        })
}

/// The Unix second now, the clock worlds expire by.
pub(crate) fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
        })
}

/// The hub that logins and the way home go to: the newest served hub, or a fresh one made and
/// served now when it has expired ([`WorldHost::serve_new_hub`]), or, while that one is full,
/// another with room ([`with_room`]). `None` without a hub, or when a fresh one cannot be served.
pub(crate) async fn live_hub(shared: &Arc<Shared>) -> Option<Arc<Instance>> {
    let main = main_hub(shared).await?;
    Some(
        with_room(shared, Overflow::Hub, main)
            .await
            .unwrap_or_else(|(main, _)| main),
    )
}

/// The hub of [`live_hub`] whether full or not.
async fn main_hub(shared: &Arc<Shared>) -> Option<Arc<Instance>> {
    let live = |hub: &Arc<Instance>| {
        !libretrv_world::world_expired(&hub.world, shared.world_lifetime, unix_now())
    };
    if let Some(hub) = shared.worlds.hub().filter(live) {
        return Some(hub);
    }
    let _creating = shared.worlds.creation_lock().lock().await;
    // Another login may have made it while this one waited.
    if let Some(hub) = shared.worlds.hub().filter(live) {
        return Some(hub);
    }
    let now = unix_now();
    let expired = shared.worlds.hub()?;
    let previous = expired.world.id;
    let made = serve_made(shared, "a fresh hub", move |store, host| {
        host.serve_hub_after(store, previous, now)?
            .ok_or_else(|| WorldError::InvalidConfig("the hub has not expired".into()))
    })
    .await;
    match made {
        Ok(hub) => {
            info!(world = %hub.world.id, port = hub.port, "a fresh hub is served: the last one expired");
            // The expired hub ends once its last player left.
            let fresh = hub.world.id;
            expired
                .host
                .post_world(move |_, host| host.retire_hub(fresh));
            Some(hub)
        }
        // The expired hub still serves rather than nobody.
        Err(_) => shared.worlds.hub(),
    }
}

/// The newest served Sky Realm, unless it has expired.
fn served_sky(shared: &Shared) -> Option<Arc<Instance>> {
    shared
        .worlds
        .all()
        .into_iter()
        .filter(|instance| instance.world.kind == WorldKind::SkyRealm && !instance.world.overflow)
        .max_by_key(|instance| instance.world.id)
        .filter(|instance| {
            !libretrv_world::world_expired(&instance.world, shared.world_lifetime, unix_now())
        })
}

/// The Sky Realm, served: the live one trvd serves, else the store's, made now with a fresh seed
/// when there is none or it expired ([`libretrv_world::Registry::sky_world`]), on the next free
/// world port. `Err` holds the refusal's code.
async fn serve_sky(shared: &Arc<Shared>) -> Result<Arc<Instance>, i32> {
    let _creating = shared.worlds.creation_lock().lock().await;
    // Another request may have made it while this one waited.
    if let Some(instance) = served_sky(shared) {
        return Ok(instance);
    }
    let (now, seed) = (unix_now(), fresh_seed());
    let instance = serve_made(shared, "the Sky Realm", move |store, host| {
        host.serve_sky_world(store, now, seed)
    })
    .await?;
    info!(world = %instance.world.id, port = instance.port, "the Sky Realm is served from a visit");
    Ok(instance)
}

/// The newest served adventure2 world `key` of `level`, unless it has expired.
fn served_adventure2(shared: &Shared, key: WorldKey, level: ZoneLevel) -> Option<Arc<Instance>> {
    let of_level = |instance: &Arc<Instance>| {
        let made = libretrv_world::worlds::TierWorld::of_row(&instance.world);
        made.is_some_and(|made| {
            made.realm == libretrv_world::worlds::Realm::Adventure2(key) && made.tier == level
        })
    };
    (shared.worlds.all().into_iter())
        .filter(|instance| !instance.world.overflow && of_level(instance))
        .max_by_key(|instance| instance.world.id)
        .filter(|instance| {
            !libretrv_world::world_expired(&instance.world, shared.world_lifetime, unix_now())
        })
}

/// The adventure2 world `key` of `level`, served: the live one trvd serves, else the store's,
/// made now with a fresh seed when there is none or it expired
/// ([`libretrv_world::Registry::adventure2_world`]), on the next free world port. `Err` holds the
/// refusal's code.
async fn serve_adventure2(
    shared: &Arc<Shared>,
    key: WorldKey,
    level: ZoneLevel,
) -> Result<Arc<Instance>, i32> {
    let _creating = shared.worlds.creation_lock().lock().await;
    if let Some(instance) = served_adventure2(shared, key, level) {
        return Ok(instance);
    }
    let (now, seed) = (unix_now(), fresh_seed());
    let instance = serve_made(shared, "an adventure2 world", move |store, host| {
        host.serve_adventure2_world(store, key, level, now, seed)
    })
    .await?;
    info!(world = %instance.world.id, port = instance.port, %key, %level, "an adventure2 world is served from a visit");
    Ok(instance)
}

/// Whether `instance` takes one more player under `limits.world_players`: fewer sessions are in
/// it or on their way there than the cap.
fn has_room(shared: &Shared, instance: &Instance) -> bool {
    let cap = shared.world_players;
    cap.is_none_or(|cap| shared.registry.assigned_count(instance.world.id) < cap)
}

/// Whether `instance`, a hub, an adventure world or a Sky Realm, holds `limits.world_players`
/// already, so that a join of it by its id (a friend's) is refused `$WorldFullError`.
pub(crate) fn full(shared: &Shared, instance: &Instance) -> bool {
    let capped = matches!(
        instance.world.kind,
        WorldKind::Hub | WorldKind::Adventure | WorldKind::SkyRealm
    );
    capped && !has_room(shared, instance)
}

/// Whether `instance` is a live world of `of`'s kind, its main world or one made beside it.
fn of_kind(shared: &Shared, of: Overflow, instance: &Instance) -> bool {
    let world = &instance.world;
    let kind = match of {
        Overflow::Hub => world.kind == WorldKind::Hub,
        Overflow::Tier(tier) => world.tier == Some(tier.get()) && world.kind != WorldKind::SkyRealm,
        Overflow::Sky => world.kind == WorldKind::SkyRealm,
    };
    kind && !libretrv_world::world_expired(world, shared.world_lifetime, unix_now())
}

/// A world of `of`'s kind with room for one more player (module docs, `limits.world_players`):
/// `main`, the one its kind's visits go to, while it has room; else the oldest served overflow
/// world of the kind with room; else one made now beside `main`
/// ([`WorldHost::serve_overflow`]), which ends once empty ([`end_idle_overflow`]). The
/// count is of sessions assigned, so joins that pick a world at the same instant may pass the
/// cap by their number (ours, as the tutorial's). `Err` holds `main` and the code when no world
/// could be made: the caller sends the player to `main` or refuses `$WorldFullError`.
async fn with_room(
    shared: &Arc<Shared>,
    of: Overflow,
    main: Arc<Instance>,
) -> Result<Arc<Instance>, (Arc<Instance>, i32)> {
    if has_room(shared, &main) {
        return Ok(main);
    }
    let _creating = shared.worlds.creation_lock().lock().await;
    let mut others: Vec<Arc<Instance>> = (shared.worlds.all().into_iter())
        .filter(|instance| instance.world.overflow && of_kind(shared, of, instance))
        .collect();
    others.sort_by_key(|instance| instance.world.id);
    // The main world first: a player may have left it while this one waited.
    let room = std::iter::once(&main)
        .chain(&others)
        .find(|i| has_room(shared, i));
    if let Some(instance) = room {
        return Ok(Arc::clone(instance));
    }
    let (beside, seed) = (main.world.id, fresh_seed());
    let made = serve_made(shared, "an overflow world", move |store, host| {
        host.serve_overflow(store, beside, of, seed)
    });
    match made.await {
        Ok(instance) => {
            info!(world = %instance.world.id, full = %beside, port = instance.port, "a world is served beside a full one");
            Ok(instance)
        }
        Err(code) => Err((main, code)),
    }
}

/// A fresh world's seed: random, else the clock's nanoseconds when the OS has no random.
fn fresh_seed() -> u32 {
    let mut bytes = [0u8; 4];
    match crate::token::fill_random(&mut bytes) {
        Ok(()) => u32::from_le_bytes(bytes),
        Err(_) => std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.subsec_nanos()),
    }
}

/// The served geode hub.
fn served_geode(shared: &Shared) -> Option<Arc<Instance>> {
    let mut all = shared.worlds.all().into_iter();
    all.find(|instance| instance.world.kind == WorldKind::GeodeHub)
}

/// The geode hub, served: the one trvd serves, else the store's, made now when there is none
/// ([`WorldHost::serve_geode_hub`]), on the next free world port. `Err` holds the refusal's code:
/// `$WorldNotFound` without `world.geode_hub`, as before trvd served it.
async fn serve_geode(shared: &Arc<Shared>) -> Result<Arc<Instance>, i32> {
    if shared.geode_entry.is_none() {
        return Err(protocol::WORLD_NOT_FOUND);
    }
    let _creating = shared.worlds.creation_lock().lock().await;
    // Another request may have made it while this one waited.
    if let Some(instance) = served_geode(shared) {
        return Ok(instance);
    }
    let instance = serve_made(shared, "the geode hub", |store, host| {
        host.serve_geode_hub(store)
    })
    .await?;
    info!(world = %instance.world.id, port = instance.port, "the geode hub is served from a visit");
    Ok(instance)
}

/// The most players one tutorial world takes, those on their way in among them (the owner's
/// answer: one shared tutorial world per 32 players; OBSERVED `NM_WORLD_INFO` f7 32 and 12 others
/// passing through the captured one).
pub(crate) const TUTORIAL_CAPACITY: usize = 32;

/// The newest served tutorial world, unless it has expired.
fn served_tutorial(shared: &Shared) -> Option<Arc<Instance>> {
    (shared.worlds.all().into_iter())
        .filter(|instance| instance.world.kind == WorldKind::Tutorial)
        .max_by_key(|instance| instance.world.id)
        .filter(|instance| {
            !libretrv_world::world_expired(&instance.world, shared.world_lifetime, unix_now())
        })
}

/// A tutorial world with room, served: the newest live one while fewer than
/// [`TUTORIAL_CAPACITY`] sessions are in it or on their way, else the store's newest, else one
/// made now with a fresh seed, a full one left to its players
/// ([`WorldHost::serve_tutorial_world`]). `Err` holds the refusal's code: `$WorldNotFound` while
/// trvd serves no tutorial (`world.tutorial` off).
pub(crate) async fn serve_tutorial(shared: &Arc<Shared>) -> Result<Arc<Instance>, i32> {
    if !shared.serves_tutorial() {
        return Err(protocol::WORLD_NOT_FOUND);
    }
    let _creating = shared.worlds.creation_lock().lock().await;
    let served = served_tutorial(shared);
    let room = |instance: &Arc<Instance>| {
        shared.registry.assigned_count(instance.world.id) < TUTORIAL_CAPACITY
    };
    if let Some(instance) = served.as_ref().filter(|instance| room(instance)) {
        return Ok(Arc::clone(instance));
    }
    let (now, seed, fresh) = (unix_now(), fresh_seed(), served.is_some());
    let instance = serve_made(shared, "a tutorial world", move |store, host| {
        host.serve_tutorial_world(store, now, seed, fresh)
    })
    .await?;
    info!(world = %instance.world.id, port = instance.port, full = fresh, "a tutorial world is served");
    Ok(instance)
}

/// The served lobby.
fn served_lobby(shared: &Shared) -> Option<Arc<Instance>> {
    let mut all = shared.worlds.all().into_iter();
    all.find(|instance| instance.world.kind == WorldKind::TowerLobby)
}

/// The Shadow Tower's lobby, served: the one trvd serves, else the store's, made now when there
/// is none ([`WorldHost::serve_lobby`]), on the next free world port. `Err` holds the refusal's
/// code.
async fn serve_lobby(shared: &Arc<Shared>) -> Result<Arc<Instance>, i32> {
    let _creating = shared.worlds.creation_lock().lock().await;
    if let Some(instance) = served_lobby(shared) {
        return Ok(instance);
    }
    serve_made(shared, "the Shadow Tower's lobby", |store, host| {
        host.serve_lobby(store)
    })
    .await
}

/// The adventure world of `tier`, served: the one trvd serves, else the store's, made now when
/// the tier has none ([`libretrv_world::Registry::tier_world`]), on the next free world port.
/// `Err` holds the refusal's code.
async fn serve_tier(shared: &Arc<Shared>, tier: ZoneLevel) -> Result<Arc<Instance>, i32> {
    let _creating = shared.worlds.creation_lock().lock().await;
    // Another request may have made it while this one waited.
    if let Some(instance) = served_tier(shared, tier) {
        return Ok(instance);
    }
    let what = format!("the world of tier {tier}");
    // A fresh world gets new land.
    let (now, seed) = (unix_now(), fresh_seed());
    let instance = serve_made(shared, &what, move |store, host| {
        host.serve_tier_world(store, tier, now, seed)
    })
    .await?;
    info!(world = %instance.world.id, %tier, port = instance.port, "the tier's world is served from a visit");
    Ok(instance)
}

/// The served world of `club`.
fn served_club(shared: &Shared, club: ClubId) -> Option<Arc<Instance>> {
    let mut all = shared.worlds.all().into_iter();
    all.find(|instance| instance.club == Some(club))
}

/// `club`'s world, served: the one trvd serves, else the store's loaded now
/// ([`WorldHost::serve_club_world`]) on the next free world port; either way a fresh linger, for
/// the player on its way in. `Err` holds the refusal's code.
async fn serve_club(shared: &Arc<Shared>, club: ClubId) -> Result<Arc<Instance>, i32> {
    let _creating = shared.worlds.creation_lock().lock().await;
    let instance = match served_club(shared, club) {
        Some(instance) => instance,
        None => {
            let made = serve_made(shared, "a club's world", move |store, host| {
                host.serve_club_world(store, club)
            });
            let instance = made.await?;
            info!(world = %instance.world.id, %club, port = instance.port, "a club's world is served");
            instance
        }
    };
    let world = instance.world.id;
    instance
        .host
        .post_world(move |_, host| host.keep_club_world(world));
    Ok(instance)
}

/// A world made for one run of `pads`, its rooms, named after `label`, its floor's zone level
/// `level`, served on the next free world port ([`WorldHost::serve_run`]);
/// [`Destination::Run`] takes a player there. `Err` holds the refusal's code.
pub(crate) async fn serve_run(
    shared: &Arc<Shared>,
    pads: Pads,
    label: String,
    level: Option<ZoneLevel>,
) -> Result<Arc<Instance>, i32> {
    let _creating = shared.worlds.creation_lock().lock().await;
    serve_made(shared, "a run's world", move |store, host| {
        host.serve_run(store, pads, &label, level)
    })
    .await
}

/// The game of the coin game the hub's run is now, for `account`'s player on its way in: the open
/// one while its lobby has a seat for it, else one made now ([`WorldHost::serve_minigame`]) and
/// open from then on; either way a fresh linger. The seat is held until the player's world login
/// is due ([`WorldHost::minigame_seat`]). `Err` holds the refusal's code: no coin game runs, or
/// its world cannot be made.
async fn serve_minigame(shared: &Arc<Shared>, account: AccountId) -> Result<Arc<Instance>, i32> {
    let Some(minigames) = &shared.minigames else {
        return Err(protocol::WORLD_NOT_FOUND);
    };
    let held = shared
        .challenge_override
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let run = shared
        .schedule
        .run_with(&held, crate::tower::now_ms(), None);
    let Some(run) = run.filter(|run| minigames.plays(&run.key)) else {
        return Err(protocol::WORLD_NOT_FOUND);
    };
    let hold = WORLD_INFO_AFTER_TRANSFER + shared.timeouts.world_login;
    let _creating = shared.worlds.creation_lock().lock().await;
    let open = *shared
        .open_minigame
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(instance) = open.and_then(|world| served(shared, world)) {
        let (world, wanted) = (instance.world.id, run.clone());
        let seat = move |_: &mut Store, host: &mut WorldHost| {
            host.minigame_seat(world, &wanted, account, hold)
        };
        if instance.host.call_world(seat).await.unwrap_or(false) {
            instance
                .host
                .post_world(move |_, host| host.keep_minigame(world));
            return Ok(instance);
        }
    }
    let (key, wanted) = (run.key.clone(), run.clone());
    let instance = serve_made(shared, "a coin game", move |store, host| {
        host.serve_minigame(store, &key, run)
    })
    .await?;
    let world = instance.world.id;
    let seat = move |_: &mut Store, host: &mut WorldHost| {
        host.keep_minigame(world);
        host.minigame_seat(world, &wanted, account, hold)
    };
    let _ = instance.host.call_world(seat).await;
    *shared
        .open_minigame
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(world);
    info!(world = %world, port = instance.port, "a coin game's world is served");
    Ok(instance)
}

/// The match of `world` for `account`'s player on its way in through the hub's portal, while its
/// lobby has a seat for it, held until the player's world login is due
/// ([`WorldHost::pvp_seat`]); a fresh linger. `Err` holds the refusal's code: no such match, or
/// no seat.
async fn seat_in_match(
    shared: &Arc<Shared>,
    account: AccountId,
    world: WorldId,
) -> Result<Arc<Instance>, i32> {
    let instance = served(shared, world)
        .filter(|instance| instance.world.kind == WorldKind::Minigame)
        .ok_or(protocol::WORLD_NOT_FOUND)?;
    let hold = WORLD_INFO_AFTER_TRANSFER + shared.timeouts.world_login;
    let mates = crate::pvp_teams::mates_of(shared, account);
    let seat = move |_: &mut Store, host: &mut WorldHost| {
        let seated = host.pvp_seat(world, account, mates, hold);
        if seated {
            host.keep_minigame(world);
        }
        seated
    };
    if instance.host.call_world(seat).await.unwrap_or(false) {
        Ok(instance)
    } else {
        Err(protocol::WORLD_FULL)
    }
}

/// A private PvP match of the mode at `mode` (`crate::world::host`'s `duel`): served now on
/// data/minigames.yaml's map, not shown at the hub's portal, and `players` taken in, each as a
/// world change into a match is, a puppet as its trip is.
async fn private_match(shared: &Arc<Shared>, mode: u8, players: [AccountId; 2]) {
    let Some(minigames) = &shared.minigames else {
        return;
    };
    let data = &minigames.data.pvp;
    let Some((key, look)) = data.modes.iter().nth(usize::from(mode)) else {
        return;
    };
    let setup = crate::world::host::MatchSetup {
        mode: key.clone(),
        map: data.map.clone(),
        kills: look.kills,
        play_s: data.play_s,
    };
    let served = {
        let _creating = shared.worlds.creation_lock().lock().await;
        serve_made(shared, "a private PvP match", move |store, host| {
            host.serve_pvp(store, setup)
        })
        .await
    };
    let world = match served {
        Ok(instance) => instance.world.id,
        Err(code) => {
            warn!(code, "a private PvP match was not served");
            return;
        }
    };
    info!(world = %world, mode = key, "a private PvP match is open");
    for account in players {
        if let Some(session) = shared.registry.in_world(account) {
            let _ = change_world(shared, &session, Destination::Pvp(world)).await;
        } else if let Some(puppet) = shared.puppets.of_account(account) {
            move_puppet(shared, puppet, account, Destination::Pvp(world)).await;
        }
    }
}

/// `pvp.open`: a PvP match of `setup` in a world made now ([`WorldHost::serve_pvp`]), its lobby
/// the one the hub's portal leads to; reported as `pvp.show` reports it.
///
/// # Errors
///
/// [`PvpRefusal`](crate::world::host::PvpRefusal) for a server without the archive, a mode or a
/// map it lacks, or a world it cannot serve.
pub(crate) async fn open_pvp(
    shared: &Arc<Shared>,
    params: libretrv_admin::PvpOpenParams,
) -> Result<libretrv_admin::results::PvpReport, crate::world::host::PvpRefusal> {
    use crate::world::host::{OpenMatch, PvpRefusal};
    let refused = |refusal: PvpRefusal| {
        shared.telemetry.refused(&refusal);
        refusal
    };
    let Some(minigames) = &shared.minigames else {
        return Err(refused(PvpRefusal::NoArchive));
    };
    let data = &minigames.data.pvp;
    let Some(mode) = data.modes.get(&params.mode) else {
        return Err(refused(PvpRefusal::NoMode(params.mode)));
    };
    let map = params.map.unwrap_or_else(|| data.map.clone());
    if minigames.pvp_map(&map).is_none() {
        return Err(refused(PvpRefusal::NoMap(map)));
    }
    let setup = crate::world::host::MatchSetup {
        mode: params.mode.clone(),
        map,
        kills: params.kills.unwrap_or(mode.kills),
        play_s: params
            .minutes
            .map_or(data.play_s, |minutes| f64::from(minutes) * 60.0),
    };
    let portal = mode.portal.clone();
    let instance = {
        let _creating = shared.worlds.creation_lock().lock().await;
        serve_made(shared, "a PvP match", move |store, host| {
            host.serve_pvp(store, setup)
        })
        .await
        .map_err(|code| refused(PvpRefusal::Unserved(code)))?
    };
    let world = instance.world.id;
    *shared
        .pvp_open
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(OpenMatch { world, portal });
    info!(world = %world, port = instance.port, mode = params.mode, "a PvP match is open");
    let report = move |_: &mut Store, host: &mut WorldHost| host.pvp_report(world);
    let report = instance.host.call_world(report).await.ok().flatten();
    report.ok_or_else(|| refused(PvpRefusal::Unserved(protocol::WORLD_NOT_FOUND)))
}

/// Whether `world`, served now, holds a PvP match, asked of its host: a coin game's world is of
/// the same kind ([`WorldHost::holds_match`]).
pub(crate) async fn holds_match(shared: &Shared, world: WorldId) -> bool {
    let Some(instance) = served(shared, world).filter(|i| i.world.kind == WorldKind::Minigame)
    else {
        return false;
    };
    let asked = move |_: &mut Store, host: &mut WorldHost| host.holds_match(world);
    instance.host.call_world(asked).await.unwrap_or(false)
}

/// `pvp.show`: the matches of the worlds served now.
pub(crate) async fn pvp_reports(shared: &Shared) -> Vec<libretrv_admin::results::PvpReport> {
    let mut reports = Vec::new();
    let games = (shared.worlds.all().into_iter()).filter(|i| i.world.kind == WorldKind::Minigame);
    for instance in games {
        let world = instance.world.id;
        let report = move |_: &mut Store, host: &mut WorldHost| host.pvp_report(world);
        reports.extend(instance.host.call_world(report).await.ok().flatten());
    }
    reports
}

/// The world named by its id, `world`: the instance that serves it, else one served now when trvd
/// serves it on demand, a club's world ([`serve_club`]) or one that stopped idle
/// ([`serve_stopped`]); `Ok(None)` for any other world. The caller holds the idle lock to read
/// until it has used the world, so that no idle stop lands before then ([`end_idle_worlds`]).
/// `Err` holds the refusal's code.
pub(crate) async fn serve_named(
    shared: &Arc<Shared>,
    world: WorldId,
) -> Result<Option<Arc<Instance>>, i32> {
    if let Some(instance) = served(shared, world) {
        return Ok(Some(instance));
    }
    let club = shared.clubs.read().club_of_world(world);
    if let Some(club) = club {
        return serve_club(shared, club).await.map(Some);
    }
    if shared.worlds.stopped(world) {
        return serve_stopped(shared, world).await.map(Some);
    }
    Ok(None)
}

/// `world`, an adventure world, the Sky Realm or the lobby that stopped idle, served again on the
/// next free world port from its rows and its keepsake, as its next visit serves it, unless it has
/// expired ([`WorldHost::serve_stopped`]). `Err` holds the refusal's code.
async fn serve_stopped(shared: &Arc<Shared>, world: WorldId) -> Result<Arc<Instance>, i32> {
    let _creating = shared.worlds.creation_lock().lock().await;
    // A visit may have served it while this one waited.
    if let Some(instance) = served(shared, world) {
        return Ok(instance);
    }
    let now = unix_now();
    let instance = serve_made(shared, "a world stopped idle", move |store, host| {
        host.serve_stopped(store, world, now)
    })
    .await?;
    info!(world = %world, port = instance.port, "a world stopped idle is served again by its id");
    Ok(instance)
}

/// A delve's world of `order`, of a fresh seed, served on the next free world port
/// ([`WorldHost::serve_delve`]) with its entry ([`crate::world::host::delves::install`]), its
/// first tier begun now; [`Destination::Delve`] takes its members there. `Err` holds the
/// refusal's code.
pub(crate) async fn serve_delve(
    shared: &Arc<Shared>,
    order: libretrv_world::delves::DelveOrder,
) -> Result<Arc<Instance>, i32> {
    let _creating = shared.worlds.creation_lock().lock().await;
    let (seed, started_ms) = (fresh_seed(), crate::tower::now_ms());
    let ordered = order.clone();
    let instance = serve_made(shared, "a delve's world", move |store, host| {
        host.serve_delve(store, &ordered, seed, started_ms)
    })
    .await?;
    crate::world::host::delves::install(&shared.hub_entry, &instance, &order, seed, started_ms);
    Ok(instance)
}

/// The delve `world` for `account`'s player on its way in: a member's while it is open, else the
/// refusal (`libretrv_world::delves::Delve::admits`), counted and shown by `OnRequestDenied`
/// (`crate::delves::public::seat_refused`), as `$WorldAccessDenied`.
async fn seat_in_delve(
    shared: &Arc<Shared>,
    account: AccountId,
    world: WorldId,
) -> Result<Arc<Instance>, i32> {
    let instance = served(shared, world)
        .filter(|instance| instance.world.kind == WorldKind::Delve)
        .ok_or(protocol::WORLD_NOT_FOUND)?;
    let seat = move |_: &mut Store, host: &mut WorldHost| host.delve_seat(world, account);
    match instance.host.call_world(seat).await {
        Ok(Ok(())) => Ok(instance),
        Ok(Err(refusal)) => {
            info!(%account, %world, %refusal, "a delve refused a player");
            crate::delves::public::seat_refused(shared, account, refusal);
            Err(protocol::WORLD_ACCESS_DENIED)
        }
        Err(_) => Err(protocol::WORLD_NOT_FOUND),
    }
}

/// How long after the ask a delve's way out goes (OBSERVED 161-226 ms, data/delves/world.yaml
/// `exit_after_ms`), drawn evenly between the two.
fn delve_exit_after() -> Duration {
    let [low, high] = crate::world::host::delves::data().world.exit_after_ms;
    let span = high.saturating_sub(low).saturating_add(1);
    Duration::from_millis(low + u64::from(fresh_seed()) % span)
}

/// Ends the delves' worlds whose players have all been gone data/delves/world.yaml's `linger_s`
/// at the instant `now` gives ([`WorldHost::end_idle_delves`]): their rows deleted, their ports
/// freed.
pub(crate) async fn end_idle_delves<F>(shared: &Shared, now: F)
where
    F: Fn() -> Instant + Clone + Send + 'static,
{
    let linger = Duration::from_secs(crate::world::host::delves::data().world.linger_s);
    let ended = {
        // Never between a delve's making and its serving, which hold the lock (`serve_delve`).
        let _creating = shared.worlds.creation_lock().lock().await;
        let delves = shared.worlds.hosts_of(|i| i.world.kind == WorldKind::Delve);
        let ends = delves.into_iter().map(|host| {
            let now = now.clone();
            async move {
                host.call_chore(move |store, host| host.end_idle_delves(store, now(), linger))
                    .await
                    .unwrap_or_default()
            }
        });
        futures::future::join_all(ends).await
    };
    let ended: Vec<WorldId> = ended.into_iter().flatten().collect();
    shared.delves.ended(&ended);
    for world in ended {
        shared.worlds.stop(world).await;
    }
}

/// data/geode/world.yaml.
fn cave_data() -> &'static libretrv_world::geode::visits::WorldData {
    libretrv_world::geode::visits::WorldData::builtin()
}

/// The cave world for `session`'s `trip` (`crate::world::host::geode::travel`, module docs): the
/// throttle settled 75-128 ms after the begin, then the newest open world of the cave with room,
/// else one made now when the throttle allows (`WORLD_THROTTLED` and `CaveThrottled` when not);
/// whether it was made.
async fn serve_cave(
    shared: &Arc<Shared>,
    session: &Session,
    trip: CaveTrip,
) -> Result<(Arc<Instance>, bool), i32> {
    use crate::world::host::geode::travel::drawn;
    let data = cave_data();
    if data.cave(trip.letter).is_none() {
        return Err(protocol::WORLD_NOT_FOUND);
    }
    let account = session.account.id;
    let here = served(shared, session.assignment().world)
        .or_else(|| shared.worlds.hub())
        .ok_or(protocol::WORLD_NOT_FOUND)?;
    // The settle, its stamp 26-73 ms after the begin, sent 75-128 ms after it (hub-flow §3).
    tokio::time::sleep_until((trip.asked + drawn(data.hub_settle.send_after_ms)).into()).await;
    let stamp = unix_ms_at(trip.asked + drawn(data.hub_settle.stamp_after_ms));
    let settle = move |store: &mut Store, host: &mut WorldHost| {
        host.cave_settle(store, account, stamp);
    };
    let _ = here.host.call_world(settle).await;
    let _creating = shared.worlds.creation_lock().lock().await;
    let room = |instance: &Instance| {
        shared.registry.assigned_count(instance.world.id) < data.placement.players
    };
    let open = shared.caves.open(trip.letter, account, Instant::now());
    if let Some(cave) = (open.into_iter())
        .filter_map(|world| served(shared, world))
        .find(|instance| room(instance))
    {
        return Ok((cave, false));
    }
    let now_ms = crate::tower::now_ms();
    let may =
        move |store: &mut Store, host: &mut WorldHost| host.cave_may_make(store, account, now_ms);
    if !here.host.call_world(may).await.unwrap_or(false) {
        info!(%account, "a cave refused: too many worlds made too soon");
        shared
            .telemetry
            .refused(&libretrv_world::geode::Refusal::CaveThrottled);
        return Err(protocol::WORLD_THROTTLED);
    }
    let (letter, seed) = (trip.letter, fresh_seed());
    let cave = serve_made(shared, "a cave's world", move |store, host| {
        host.serve_cave(store, letter, seed)
    })
    .await?;
    crate::world::host::geode::entry::install(shared, &cave, letter, seed);
    let wire = cave.wire_world_id();
    let charge = move |store: &mut Store, host: &mut WorldHost| {
        host.cave_charge(store, account, wire, now_ms)
    };
    let touch = here.host.call_world(charge).await.unwrap_or_default();
    shared
        .caves
        .made(cave.world.id, letter, account, Instant::now(), touch);
    info!(%account, world = %cave.world.id, %letter, "a cave's world made");
    Ok((cave, true))
}

/// The Unix ms of `at`, by the wall clock now.
fn unix_ms_at(at: Instant) -> i64 {
    let now = crate::tower::now_ms();
    let ago = Instant::now().saturating_duration_since(at);
    let ahead = at.saturating_duration_since(Instant::now());
    now - i64::try_from(ago.as_millis()).unwrap_or(0)
        + i64::try_from(ahead.as_millis()).unwrap_or(0)
}

/// Ends the cave worlds without a player made `join_window_s` or more before `now`, and none a
/// session is on its way to ([`WorldHost::end_idle_caves`]): their rows deleted, their ports
/// freed.
pub(crate) async fn end_idle_caves(shared: &Shared, now: Instant) {
    let window = Duration::from_secs(cave_data().placement.join_window_s);
    let ended = {
        // Never between a cave's making and its serving, which hold the lock (`serve_cave`).
        let _creating = shared.worlds.creation_lock().lock().await;
        let used = in_use(shared);
        let caves = shared
            .worlds
            .hosts_of(|i| i.world.kind == WorldKind::GeodeCave);
        let ends = caves.into_iter().map(|host| {
            let used = used.clone();
            async move {
                let end = move |store: &mut Store, host: &mut WorldHost| {
                    host.end_idle_caves(store, now, window, &used)
                };
                host.call_chore(end).await.unwrap_or_default()
            }
        });
        futures::future::join_all(ends).await
    };
    let ended: Vec<WorldId> = ended.into_iter().flatten().collect();
    shared.caves.ended(&ended);
    for world in ended {
        shared.worlds.stop(world).await;
    }
}

/// The world `make` makes on the world host, served on the next free world port; `what` names it
/// in the log. The caller holds the creation lock. `Err` holds the refusal's code.
async fn serve_made<F>(shared: &Arc<Shared>, what: &str, make: F) -> Result<Arc<Instance>, i32>
where
    F: FnOnce(&mut Store, &mut WorldHost) -> Result<HostedWorld, WorldError> + Send + 'static,
{
    let worlds = &shared.worlds;
    let (slot, bound) = worlds
        .bind_next()
        .await
        .ok_or_else(|| {
            warn!(
                what,
                "no world port is free for it: every one from world.port_base to 65535 is taken"
            );
            protocol::WORLD_FULL
        })?
        .map_err(|error| {
            warn!(what, %error, "cannot bind its port");
            protocol::WORLD_NOT_FOUND
        })?;
    let (hosted, thread) = shared
        .threads
        .make(&shared.store, make)
        .await
        .map_err(|error| {
            warn!(what, %error, "it cannot be served");
            protocol::WORLD_NOT_FOUND
        })?;
    let Some(spawn) = hosted.spawn else {
        warn!(what, "it was made but cannot be loaded");
        thread.shutdown().await;
        return Err(protocol::WORLD_NOT_FOUND);
    };
    Ok(worlds.start(shared, hosted, spawn, slot, bound, thread))
}

/// Ends the run's worlds whose players have all been gone the tower data's `linger` at the
/// instant `now` gives ([`WorldHost::end_idle_runs`]): their rows deleted, their ports freed.
pub(crate) async fn end_idle_runs<F>(shared: &Shared, now: F)
where
    F: Fn() -> Instant + Clone + Send + 'static,
{
    let Some(desk) = &shared.tower else {
        return;
    };
    let linger = Duration::from_secs(desk.tower.data().linger);
    let ended = {
        // Never between a run's making and its serving, which hold the lock (`serve_run`):
        // an end there would leave its world served with no instance in the registry.
        let _creating = shared.worlds.creation_lock().lock().await;
        // The lobby's thread too: its stations close once their runs are gone.
        let tower = |i: &Instance| matches!(i.world.kind, WorldKind::Run | WorldKind::TowerLobby);
        let runs = shared.worlds.hosts_of(tower);
        let ends = runs.into_iter().map(|host| {
            let now = now.clone();
            async move {
                host.call_chore(move |store, host| host.end_idle_runs(store, now(), linger))
                    .await
                    .unwrap_or_default()
            }
        });
        futures::future::join_all(ends).await
    };
    for world in ended.into_iter().flatten() {
        shared.worlds.stop(world).await;
    }
}

/// Unloads the club worlds nobody has been in for data/clubs.yaml's `world.linger_s` at the
/// instant `now` gives, and those of a club gone, once empty ([`WorldHost::end_idle_clubs`]):
/// their edits written, their rows kept, their ports freed.
pub(crate) async fn end_idle_club_worlds<F>(shared: &Shared, now: F)
where
    F: Fn() -> Instant + Clone + Send + 'static,
{
    let linger = Duration::from_secs(u64::from(shared.clubs.read().data().world.linger_s));
    let ended = {
        // Never between a world's serving and its instance's start, which hold the lock.
        let _creating = shared.worlds.creation_lock().lock().await;
        let clubs = shared.worlds.all().into_iter().filter(|i| i.club.is_some());
        let ends = clubs.map(|instance| {
            let now = now.clone();
            async move {
                let end = move |store: &mut Store, host: &mut WorldHost| {
                    host.end_idle_clubs(store, now(), linger)
                };
                instance.host.call_chore(end).await.unwrap_or_default()
            }
        });
        futures::future::join_all(ends).await
    };
    for world in ended.into_iter().flatten() {
        shared.worlds.stop(world).await;
    }
}

/// Ends the coin games' worlds that have had no player for data/minigames.yaml's `linger_s` at
/// the instant `now` gives ([`WorldHost::end_idle_minigames`]): their rows deleted, their ports
/// freed.
pub(crate) async fn end_idle_minigames<F>(shared: &Shared, now: F)
where
    F: Fn() -> Instant + Clone + Send + 'static,
{
    if shared.minigames.is_none() {
        return;
    }
    let ended = {
        // Never between a game's making and its serving, which hold the lock.
        let _creating = shared.worlds.creation_lock().lock().await;
        let games = shared
            .worlds
            .hosts_of(|i| i.world.kind == WorldKind::Minigame);
        let ends = games.into_iter().map(|host| {
            let now = now.clone();
            async move {
                host.call_chore(move |store, host| host.end_idle_minigames(store, now()))
                    .await
                    .unwrap_or_default()
            }
        });
        futures::future::join_all(ends).await
    };
    for world in ended.into_iter().flatten() {
        shared.worlds.stop(world).await;
    }
}

/// The worlds a session is in or on its way to, which neither an idle stop nor an expiry ends.
fn in_use(shared: &Shared) -> BTreeSet<WorldId> {
    let mut worlds = shared.registry.assigned_worlds();
    worlds.extend(shared.worlds.occupied());
    worlds
}

/// Ends the hubs and adventure worlds that have expired at the Unix second `now` and have no
/// player, and no session on its way there ([`WorldHost::end_expired_worlds`]): their rows
/// deleted, their ports and slots freed.
pub(crate) async fn end_expired_worlds(shared: &Shared, now: i64) {
    let lifetime = shared.world_lifetime;
    let expired = |i: &Instance| libretrv_world::world_expired(&i.world, lifetime, now);
    // The hub that logins go to stays until a fresh one takes over (`live_hub`).
    let hub = shared.worlds.hub().map(|hub| hub.world.id);
    let due = |used: &BTreeSet<WorldId>| {
        let ends = |i: &Arc<Instance>| Some(i.world.id) != hub && !used.contains(&i.world.id);
        shared.worlds.all().iter().any(|i| expired(i) && ends(i))
    };
    if lifetime.is_none() || !due(&in_use(shared)) {
        return;
    }
    let ended = {
        // As an idle stop: never while a world change picks its world and assigns it, which holds
        // the idle lock to read, nor between a world's making and its serving.
        let _stopping = shared.worlds.idle_lock().write().await;
        let _creating = shared.worlds.creation_lock().lock().await;
        let used = in_use(shared);
        let ends = shared.worlds.hosts_of(expired).into_iter().map(|host| {
            let used = used.clone();
            async move {
                let end = move |store: &mut Store, host: &mut WorldHost| {
                    host.end_expired_worlds(store, now, &used)
                };
                host.call_chore(end).await.unwrap_or_default()
            }
        });
        futures::future::join_all(ends).await
    };
    for world in ended.into_iter().flatten() {
        shared.worlds.stop(world).await;
    }
}

/// Stops the adventure worlds, the Sky Realm and the lobby that no session has been in or on
/// its way to for `world.idle_stop` at `now`, counted in `empty` from the first check that found
/// each so ([`WorldHost::stop_idle`]): their threads and ports freed, their rows and keepsakes
/// kept. One that cannot come back as it was, or holds a player trvd did not count (a puppet),
/// waits another `idle_stop`. The check runs here, so a sleeping world's thread is woken only for
/// its stop.
pub(crate) async fn end_idle_worlds(
    shared: &Shared,
    empty: &mut HashMap<WorldId, Instant>,
    now: Instant,
) {
    let Some(linger) = shared.world_idle_stop else {
        return;
    };
    // An overflow world ends instead (`end_idle_overflow`).
    let stops = |instance: &Instance| {
        libretrv_world::stops_idle(instance.world.kind) && !instance.world.overflow
    };
    let candidates: Vec<WorldId> = shared
        .worlds
        .all()
        .into_iter()
        .filter(|i| stops(i))
        .map(|i| i.world.id)
        .collect();
    let used = in_use(shared);
    empty.retain(|world, _| candidates.contains(world) && !used.contains(world));
    let mut due = Vec::new();
    for world in candidates.into_iter().filter(|world| !used.contains(world)) {
        let since = *empty.entry(world).or_insert(now);
        if now.saturating_duration_since(since) >= linger {
            due.push(world);
        }
    }
    for world in due {
        let _stopping = shared.worlds.idle_lock().write().await;
        let _creating = shared.worlds.creation_lock().lock().await;
        let Some(instance) = served(shared, world).filter(|_| !in_use(shared).contains(&world))
        else {
            empty.remove(&world);
            continue;
        };
        let stop = move |store: &mut Store, host: &mut WorldHost| host.stop_idle(store, world, now);
        if instance.host.call_chore(stop).await.unwrap_or(false) {
            shared.worlds.stop(world).await;
            empty.remove(&world);
        } else {
            empty.insert(world, now);
        }
    }
}

/// How long an overflow world stays once nobody is in it or on the way there (ours: a minute,
/// so a player who steps out and back finds it).
pub(crate) const OVERFLOW_LINGER: Duration = Duration::from_secs(60);

/// Ends the overflow worlds ([`with_room`]) that no session has been in or on its way to for
/// `linger` at `now`, counted in `empty` from the first check that found each so
/// ([`WorldHost::end_overflow`]): their rows deleted, their ports freed.
pub(crate) async fn end_idle_overflow(
    shared: &Shared,
    empty: &mut HashMap<WorldId, Instant>,
    now: Instant,
    linger: Duration,
) {
    let overflow: Vec<WorldId> = (shared.worlds.all().into_iter())
        .filter(|instance| instance.world.overflow)
        .map(|instance| instance.world.id)
        .collect();
    let used = in_use(shared);
    empty.retain(|world, _| overflow.contains(world) && !used.contains(world));
    let mut due = Vec::new();
    for world in overflow.into_iter().filter(|world| !used.contains(world)) {
        let since = *empty.entry(world).or_insert(now);
        if now.saturating_duration_since(since) >= linger {
            due.push(world);
        }
    }
    for world in due {
        // As an idle stop: never while a world change picks its world and assigns it.
        let _stopping = shared.worlds.idle_lock().write().await;
        let _creating = shared.worlds.creation_lock().lock().await;
        empty.remove(&world);
        let Some(instance) = served(shared, world).filter(|_| !in_use(shared).contains(&world))
        else {
            continue;
        };
        let end = move |store: &mut Store, host: &mut WorldHost| host.end_overflow(store, world);
        if instance.host.call_chore(end).await.unwrap_or(false) {
            shared.worlds.stop(world).await;
        }
    }
}

/// Runs the clubs' fixture auto-pay (`crate::clubs::auto_pay`), [`end_idle_runs`],
/// [`end_idle_delves`], [`end_idle_caves`], [`end_idle_minigames`], [`end_idle_club_worlds`], [`end_expired_worlds`],
/// [`end_idle_worlds`] and [`end_idle_overflow`] every [`RUN_CHECK`] until trvd shuts down.
pub(crate) fn watch_worlds(shared: &Arc<Shared>) {
    let watched = Arc::clone(shared);
    shared.tracker.spawn(async move {
        let mut check = tokio::time::interval(RUN_CHECK);
        let mut empty = HashMap::new();
        let mut overflow_empty = HashMap::new();
        loop {
            tokio::select! {
                () = watched.shutdown.cancelled() => break,
                _ = check.tick() => {
                    crate::clubs::auto_pay(&watched, unix_now() * 1000).await;
                    end_idle_runs(&watched, Instant::now).await;
                    end_idle_delves(&watched, Instant::now).await;
                    end_idle_caves(&watched, Instant::now()).await;
                    end_idle_minigames(&watched, Instant::now).await;
                    end_idle_club_worlds(&watched, Instant::now).await;
                    end_expired_worlds(&watched, unix_now()).await;
                    end_idle_worlds(&watched, &mut empty, Instant::now()).await;
                    let now = Instant::now();
                    end_idle_overflow(&watched, &mut overflow_empty, now, OVERFLOW_LINGER).await;
                }
            }
        }
    });
}

/// [`change_world`]'s code for a change asked while another goes out on the world connection: the
/// client is told nothing, and gets the transfer and the assignment of the change under way alone,
/// as for one request (ours, as the Shadow Tower's stations do; `crate::tower`).
pub(crate) const CHANGE_UNDER_WAY: i32 = i32::MIN;

/// Moves `session`'s player to `to` (module docs). On a refusal its AS connection sends
/// `NM_WORLD_INFO {0: code}`, but for [`CHANGE_UNDER_WAY`], and `Err` holds the code.
pub(crate) async fn change_world(
    shared: &Arc<Shared>,
    session: &Arc<Session>,
    to: Destination,
) -> Result<(), i32> {
    let result = change(shared, session, to).await;
    if let Err(code) = result {
        info!(session = session.id, ?to, code, "world change refused");
        if code != CHANGE_UNDER_WAY {
            refuse(session, code);
        }
    }
    result
}

/// [`with_room`]'s world, or its refusal's code: `$WorldFullError` when it found the kind's
/// worlds full and could make no other.
fn full_refused(room: Result<Arc<Instance>, (Arc<Instance>, i32)>) -> Result<Arc<Instance>, i32> {
    room.map_err(|(_, code)| code)
}

/// Refuses a world change of `session` with `code`: `NM_WORLD_INFO {0: code}` on its AS
/// connection, the player left where it is.
pub(crate) fn refuse(session: &Session, code: i32) {
    if !session.post_travel(vec![vec![protocol::world_change_refused(session.id, code)]]) {
        warn!(
            session = session.id,
            "the refusal could not be queued for the AS connection"
        );
    }
}

async fn change(shared: &Arc<Shared>, session: &Arc<Session>, to: Destination) -> Result<(), i32> {
    // No idle stop between the target's choice and the assignment (`end_idle_worlds`).
    let _changing = shared.worlds.idle_lock().read().await;
    // A cave made for this change: its assignment alone in its frame (`serve_cave`).
    let mut fresh = false;
    let target = match to {
        Destination::Hub => live_hub(shared).await,
        Destination::Tier(tier) => {
            admit(shared, session, tier).await?;
            let main = match served_tier(shared, tier) {
                Some(instance) => instance,
                None => serve_tier(shared, tier).await?,
            };
            Some(full_refused(
                with_room(shared, Overflow::Tier(tier), main).await,
            )?)
        }
        // An admin's `world.tp`: a club's world, or one stopped idle, is served on demand.
        Destination::World(world) => serve_named(shared, world).await?,
        Destination::Lobby => {
            admit(shared, session, crate::world::content::LOBBY_LEVEL).await?;
            Some(serve_lobby(shared).await?)
        }
        // The atlas item's `ZoneRankPowerRank {4}` (FACT), as a tier of its level.
        Destination::SkyRealm => {
            admit(shared, session, libretrv_world::worlds::SKY_LEVEL).await?;
            let main = match served_sky(shared) {
                Some(instance) => instance,
                None => serve_sky(shared).await?,
            };
            Some(full_refused(with_room(shared, Overflow::Sky, main).await)?)
        }
        // The atlas item's `ZoneRankPowerRank` of its level (FACT), as a tier of its level; no
        // world beside a full one (ours).
        Destination::Adventure2(key, level) => {
            admit(shared, session, level).await?;
            let world = match served_adventure2(shared, key, level) {
                Some(instance) => instance,
                None => serve_adventure2(shared, key, level).await?,
            };
            if !has_room(shared, &world) {
                return Err(protocol::WORLD_FULL);
            }
            Some(world)
        }
        // No level gate (OBSERVED: a player of about level 8 joined).
        Destination::GeodeHub => Some(serve_geode(shared).await?),
        Destination::Run(world) => {
            served(shared, world).filter(|instance| instance.world.kind == WorldKind::Run)
        }
        Destination::Minigame => Some(serve_minigame(shared, session.account.id).await?),
        Destination::Pvp(world) => Some(seat_in_match(shared, session.account.id, world).await?),
        // Opened by its trip alone (`serve_trips`).
        Destination::Private { .. } => return Err(protocol::WORLD_NOT_FOUND),
        Destination::Tutorial => Some(serve_tutorial(shared).await?),
        Destination::Delve(world) => Some(seat_in_delve(shared, session.account.id, world).await?),
        Destination::Cave(trip) => {
            let (cave, made) = serve_cave(shared, session, trip).await?;
            fresh = made;
            // The transfer 169-310 ms after the begin (OBSERVED).
            let after = crate::world::host::geode::travel::drawn(cave_data().transfer.after_ms);
            tokio::time::sleep_until((trip.asked + after).into()).await;
            Some(cave)
        }
        Destination::CaveDeath => Some(serve_geode(shared).await?),
        Destination::Club(club) => {
            crate::clubs::admits(shared, session, club)?;
            Some(serve_club(shared, club).await?)
        }
    }
    .ok_or_else(|| {
        let what = match to {
            Destination::Hub => "hub",
            Destination::Run(_) => "run",
            _ => "world",
        };
        shared
            .telemetry
            .issue("crash_risk", &format!("unserved_world/{what}"));
        protocol::WORLD_NOT_FOUND
    })?;
    let from = served(shared, session.assignment().world);
    let from_kind = (from.as_ref()).map_or(libretrv_store::WorldKind::Hub, |instance| {
        instance.world.kind
    });
    let from_key = from
        .map(|instance| instance.portal_key.clone())
        .unwrap_or_default();
    if from_kind == WorldKind::Delve {
        tokio::time::sleep(delve_exit_after()).await;
    }
    if from_kind == WorldKind::GeodeCave {
        shared
            .caves
            .left(session.account.id, session.assignment().world);
        if to == Destination::CaveDeath {
            let wait = cave_data().exits.death_ms;
            tokio::time::sleep(crate::world::host::geode::travel::drawn(wait)).await;
        }
    }
    let transfer = protocol::world_transfer(from_kind, target.world.kind, &target.portal_key);
    let assignment = Assignment {
        world: target.world.id,
        world_name: target.world.name.clone(),
    };
    let left = shared
        .registry
        .change_world(session, assignment, transfer)
        .map_err(|refusal| {
            info!(session = session.id, %refusal, "no world change");
            shared.telemetry.refused(&refusal);
            match refusal {
                ChangeRefusal::ChangeUnderWay => CHANGE_UNDER_WAY,
                _ => protocol::WORLD_ACCESS_DENIED,
            }
        })?;
    session.set_left(from_key);
    let info = protocol::WorldInfo {
        host: shared.worlds.public_address().to_owned(),
        port: target.port,
        world_id: target.wire_world_id(),
        kind: target.world.kind,
        level: target.info_level(),
    };
    let muted = crate::moderation::muted_world_channels(session);
    let mut frames = protocol::world_change_notices(
        session.id,
        protocol::wire_world_id(left.world.0),
        &info,
        muted,
    );
    // A made cave's assignment goes alone, once its world is up (OBSERVED, gap-2-6 §11).
    if fresh && let Some(info) = frames.last_mut().and_then(Vec::pop) {
        frames.push(vec![info]);
    }
    let session = Arc::clone(session);
    tokio::spawn(async move {
        tokio::select! {
            () = tokio::time::sleep(WORLD_INFO_AFTER_TRANSFER) => {}
            () = session.cancel.cancelled() => return,
        }
        if session.post_travel(frames) {
            info!(session = session.id, world = %info.world_id, port = info.port, "world change: the new world assigned");
        } else {
            warn!(
                session = session.id,
                "the new world assignment could not be queued for the AS connection"
            );
        }
    });
    Ok(())
}

/// Reads the inner fields of an `AUTH_SESSION_DATA` whose inner message is a world-change
/// request, without its typed form: `SD_JOIN_WORLD`'s typed form asks for fields the atlas's hub
/// join leaves out (FACT, w1 section 3.2). Within `limits`, the connection's, as every other
/// inner message is read: `None` for a body over them, refused before its fields are allocated.
pub(crate) fn request_fields(
    envelope: &wire::AuthSessionData,
    limits: ParseLimits,
) -> Option<Vec<RawField>> {
    envelope.body.parse_with(limits).ok()
}

#[cfg(test)]
mod tests {
    use libretrv_world::tower::{Tower, TowerData};

    use super::*;

    fn int(num: u32, value: i64) -> RawField {
        RawField::int(num, value)
    }

    #[test]
    fn a_join_request_over_the_parse_limits_is_refused_unread() {
        use libretrv_codec::Message;

        // 2,000 one-byte fields (field 0, wire 0): ~96 KB of fields from a 2 KB body.
        let mut body = vec![0u8; 2000];
        body.push(0x0f);
        let envelope = wire::AuthSessionData {
            body: libretrv_codec::EnvelopePayload(body.into()),
            inner_type: Some(wire::SdJoinWorld::TYPE_ID),
            ..wire::AuthSessionData::default()
        };
        assert!(request_fields(&envelope, protocol::IN_GAME_LIMITS).is_none());
    }

    #[test]
    fn placed_portals_lead_where_their_data_says() {
        let portal = |kind, level, hub| PlacedPortal {
            kind,
            level,
            hub,
            key: None,
        };
        let to = |kind, level, hub| portal_destination(&portal(kind, level, hub), false, &[]);
        // The install's Hub Portal (hub −1) and Trove Hub Portal (0) to the hub; the geode's not
        // while trvd serves no geode hub, else to it.
        assert_eq!(to(HUB_PORTAL, 0, -1), Some(Destination::Hub));
        assert_eq!(to(HUB_PORTAL, 0, 0), Some(Destination::Hub));
        assert_eq!(to(HUB_PORTAL, 0, GEODE_HUB), None);
        let geode = portal(HUB_PORTAL, 0, GEODE_HUB);
        assert_eq!(
            portal_destination(&geode, true, &[]),
            Some(Destination::GeodeHub)
        );
        let novice = ZoneLevel::new(0).unwrap();
        assert_eq!(to(ADVENTURE_PORTAL, 0, -1), Some(Destination::Tier(novice)));
        assert_eq!(to(SKY_PORTAL, 4, -1), Some(Destination::SkyRealm));
        // The Potion of Learning's portal to a tutorial world; a Fae Wilds in a Bottle's (rank 5,
        // zone level 4) to the world of its level.
        assert_eq!(to(TUTORIAL_PORTAL, 0, -1), Some(Destination::Tutorial));
        let rank5 = ZoneLevel::new(4).unwrap();
        assert_eq!(to(ADVENTURE_PORTAL, 4, -1), Some(Destination::Tier(rank5)));
        // A return portal (type 3): no world trvd keeps a record of.
        assert_eq!(to(3, 0, -1), None);
        // Type 14 by its key (notes/water/plan.md D1c): a Drowned World rank-9 portal to the
        // Drowned World of level 9 while it is served, the Everdark's to the Everdark, and the
        // Radiant Ruins' to the Sky Realm whatever is served.
        let keyed = |key: &str, level| PlacedPortal {
            key: Some(key.to_owned()),
            ..portal(SKY_PORTAL, level, -1)
        };
        let drowned = WorldKey::of(libretrv_world::worlds::adventure2::DROWNED).unwrap();
        let both = [drowned, WorldKey::everdark()];
        let rank9 = keyed("adventure2portal_flood", 9);
        assert_eq!(
            portal_destination(&rank9, false, &both),
            Some(Destination::Adventure2(drowned, ZoneLevel::new(9).unwrap()))
        );
        assert_eq!(portal_destination(&rank9, false, &[]), None);
        // The Cursed Skylands' rank-10 portal (notes/sky/plan.md U4 test 3).
        let skylands = WorldKey::of(libretrv_world::worlds::adventure2::SKYLANDS).unwrap();
        let rank10 = keyed("adventure2portal_highlands", 10);
        assert_eq!(
            portal_destination(&rank10, false, &[drowned, skylands]),
            Some(Destination::Adventure2(
                skylands,
                ZoneLevel::new(10).unwrap()
            ))
        );
        let shadow = keyed("adventure2portal_shadow", 12);
        assert_eq!(
            portal_destination(&shadow, false, &both),
            Some(Destination::Adventure2(
                WorldKey::everdark(),
                ZoneLevel::new(12).unwrap()
            ))
        );
        let sky = keyed("skyrealm", 4);
        assert_eq!(
            portal_destination(&sky, false, &both),
            Some(Destination::SkyRealm)
        );
    }

    #[test]
    fn the_atlas_names_a_tier_by_its_items_id() {
        use crate::world::content::tier_item_id;

        // The Novice item (level 0, field 3 left out) and Uber 1's, as the client sends them:
        // field 8 -1, field 9 four zero bytes and field 10 true, which name no world (OBSERVED,
        // the new-account capture's three atlas joins).
        let novice = tier_item_id(ZoneLevel::NOVICE);
        let observed = [
            int(8, -1),
            RawField::bytes(9, vec![0; 4]),
            RawField::uint(10, 1),
        ];
        assert_eq!(
            atlas_destination(&[&[int(0, novice)][..], &observed].concat(), &[]),
            Some(Destination::Tier(ZoneLevel::NOVICE))
        );
        let uber = ZoneLevel::new(4).unwrap();
        assert_eq!(
            atlas_destination(&[int(0, tier_item_id(uber)), int(3, 4), int(4, 4)], &[]),
            Some(Destination::Tier(uber))
        );
        // The id names the tier, whatever the level says.
        assert_eq!(
            atlas_destination(&[int(0, novice), int(3, 6)], &[]),
            Some(Destination::Tier(ZoneLevel::NOVICE))
        );
        // An id trvd's atlas does not hold (the official atlas's, its hub item's), or none.
        assert_eq!(atlas_destination(&[int(0, -3)], &[]), None);
        assert_eq!(
            atlas_destination(&[int(0, -19), int(3, 6), int(17, 1)], &[]),
            None
        );
        assert_eq!(
            atlas_destination(&[int(0, crate::world::content::HUB_ITEM_ID)], &[]),
            None
        );
        assert_eq!(atlas_destination(&[int(3, 4)], &[]), None);
        // The official sky item, which trvd serves.
        assert_eq!(
            atlas_destination(&[int(0, -46), int(3, 4), int(17, 1)], &[]),
            Some(Destination::SkyRealm)
        );
        // The Everdark's items (OBSERVED -43 level 11, -44 level 12), served with world.everdark.
        let shadow = ZoneLevel::new(12).unwrap();
        assert_eq!(atlas_destination(&[int(0, -44)], &[]), None);
        assert_eq!(
            atlas_destination(
                &[int(0, -44), int(3, 12), int(17, 1)],
                &[WorldKey::everdark()]
            ),
            Some(Destination::Adventure2(WorldKey::everdark(), shadow))
        );
        assert_eq!(
            atlas_destination(&[int(0, -43)], &[WorldKey::everdark()]),
            Some(Destination::Adventure2(
                WorldKey::everdark(),
                ZoneLevel::new(11).unwrap()
            ))
        );
        // The Drowned World's f6 items, ids -19 - (L - 6) (OBSERVED -19 level 6, -25 level 12),
        // served with world.drowned alone; the Cursed Skylands' (-29 level 8) with world.skylands.
        let drowned = WorldKey::of(libretrv_world::worlds::adventure2::DROWNED).unwrap();
        let level = |level| ZoneLevel::new(level).unwrap();
        assert_eq!(
            atlas_destination(&[int(0, -25)], &[WorldKey::everdark()]),
            None
        );
        for (id, at) in [(-19, 6), (-25, 12), (-28, 15)] {
            assert_eq!(
                atlas_destination(&[int(0, id)], &[drowned]),
                Some(Destination::Adventure2(drowned, level(at)))
            );
        }
        assert_eq!(atlas_destination(&[int(0, -29)], &[drowned]), None);
        let skylands = WorldKey::of(libretrv_world::worlds::adventure2::SKYLANDS).unwrap();
        assert_eq!(
            atlas_destination(&[int(0, -29)], &[skylands]),
            Some(Destination::Adventure2(skylands, level(8)))
        );
    }

    /// The built-in tower data's tower whose floors, Pinnacles and lobby are all `kits`' first
    /// kit, with a made-up `linger`.
    fn one_room_tower(kits: &libretrv_world::dungeons::Kits, linger: u64) -> Arc<Tower> {
        use libretrv_content::tables::{FloorLevel, FloorSet, FloorSets};

        let data = TowerData {
            linger,
            ..TowerData::builtin().clone()
        };
        let set = |floor: &libretrv_world::tower::Floor| FloorSet {
            boss: floor.set.clone(),
            name: String::new(),
            levels: vec![FloorLevel::default(); 3],
        };
        let sets = FloorSets {
            sets: data.floors.iter().map(set).collect(),
            ..FloorSets::default()
        };
        let room = libretrv_content::dungeon::Kit::clone(&kits.list()[0]);
        Arc::new(Tower::new(data, &sets, kits, |_| Ok(room.clone())).unwrap())
    }

    /// A run's world goes a linger after its last player left, not sooner, while the hub stays.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_runs_world_goes_its_linger_after_its_last_player_left() {
        use libretrv_frame::FramingKeys;
        use libretrv_store::{Actor, NewObject};
        use libretrv_world::dungeons::Spot;
        use libretrv_world::{EntityId, SessionId};

        use crate::world::build::BuildRequest;
        use crate::world::host::{Join, Seat, outbox};

        let kits = crate::world::host::tests::one_room_kits();
        let linger = Duration::from_secs(20);
        let server = crate::ServerBuilder::new(FramingKeys::new([1; 16], [2; 16]), "TEST-1")
            .store(Store::open_in_memory().unwrap())
            .hub_entry(Arc::new(crate::HubEntry::synthetic(None).unwrap()))
            .tower(one_room_tower(&kits, linger.as_secs()))
            .start()
            .await
            .unwrap();
        let shared = Arc::clone(&server.shared);
        let kit = Arc::clone(&kits.list()[0]);
        let layout = libretrv_world::dungeons::assemble(&kit, 0).unwrap();
        let pads = Pads::new([(kit, layout)], kits.source().as_ref()).unwrap();
        // The floor under the room's boss spot, in reach of the player at the room's plug.
        let mut spots = pads.rooms()[0].spots().into_iter();
        let [x, y, z] = spots.find(|(spot, _)| *spot == Spot::Boss).unwrap().1;
        let floor = [x, y - 1, z];
        let run = serve_run(&shared, pads, "run".to_owned(), None)
            .await
            .unwrap();
        let (world, port) = (run.world.id, run.port);
        assert_eq!(run.world.kind, WorldKind::Run);

        let player = SessionId(1);
        let entered = run.host.call_world(move |store, host| {
            let admin = Actor::Admin { uid: 1, pid: 1 };
            let account = store
                .accounts()
                .allow(admin, "test-glyph-runner", Some("Runner"));
            let join = Join {
                world,
                session: player,
                account: account.unwrap().id,
                entity: EntityId(41),
                outbox: outbox().0,
                map: None,
                seat: Seat::Puppet { visible: true },
                embedded: Vec::new(),
                shown_name: None,
                clock: None,
                started: None,
            };
            let joined = host.join(store, join).is_ok();
            let destroy = BuildRequest::Destroy { pos: floor };
            host.build(store, player, destroy, Instant::now());
            // What the server leaves in it, as a room's objects will.
            let object = NewObject {
                path: "placeable/crafting/forge_basic".to_owned(),
                pos: [x, y, z + 1],
                rotation: 0,
                owner: None,
                item: None,
            };
            let placed = store.objects().place(world, &object).is_ok()
                && store.chunk_edits().upsert(world, 0, 0, 0, b"edit").is_ok();
            let edits = host
                .registry()
                .instance(world)
                .map(libretrv_world::Instance::edit_count);
            (joined && placed, edits)
        });
        // Every block of it is protected.
        assert_eq!(entered.await.unwrap(), (true, Some(0)));
        // When it left, on the world host: trvd's own check counts from no earlier instant.
        let leave = run.host.call_world(move |store, host| {
            host.leave(store, player);
            Instant::now()
        });
        let left = leave.await.unwrap();
        // Checked at once: trvd's own check, waiting out the lobby's making, would count later.
        end_idle_runs(&shared, move || left).await;
        // An empty lobby is no run: it stays however long it is empty.
        serve_lobby(&shared).await.unwrap();
        end_idle_runs(&shared, move || left + linger - Duration::from_secs(1)).await;
        assert!(served(&shared, world).is_some());
        end_idle_runs(&shared, move || left + linger + Duration::from_secs(1)).await;
        assert!(served(&shared, world).is_none());
        assert!(shared.worlds.hub().is_some(), "the hub stays");
        assert!(served_lobby(&shared).is_some(), "the lobby stays");
        let addr = std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, port));
        tokio::net::TcpListener::bind(addr).await.unwrap();
        let row = shared
            .store
            .call(move |store| store.worlds().get(world).unwrap());
        assert_eq!(row.await.unwrap(), None);
        server.shutdown().await;
    }

    /// With a lifetime of 1 s, the hub expires: the next login's hub is a fresh one on a port of
    /// its own, and trvd's own check ends the empty old one, its port free and its row gone.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_expired_hub_hands_logins_to_a_fresh_one_and_goes_once_empty() {
        use libretrv_frame::FramingKeys;

        let server = crate::ServerBuilder::new(FramingKeys::new([1; 16], [2; 16]), "TEST-1")
            .store(Store::open_in_memory().unwrap())
            .hub_entry(Arc::new(crate::HubEntry::synthetic(None).unwrap()))
            .world_lifetime(Some(Duration::from_secs(1)))
            .start()
            .await
            .unwrap();
        let shared = Arc::clone(&server.shared);
        let old = live_hub(&shared).await.unwrap();
        tokio::time::sleep(Duration::from_millis(1100)).await;
        let fresh = live_hub(&shared).await.unwrap();
        assert_ne!(fresh.world.id, old.world.id);
        assert_ne!(fresh.port, old.port);
        assert_eq!(fresh.world.kind, WorldKind::Hub);
        assert_eq!(
            shared.worlds.hub().map(|hub| hub.world.id),
            Some(fresh.world.id)
        );
        let mut waited = Duration::ZERO;
        while served(&shared, old.world.id).is_some() {
            assert!(waited < RUN_CHECK * 5, "the expired hub is still served");
            tokio::time::sleep(Duration::from_millis(100)).await;
            waited += Duration::from_millis(100);
        }
        let addr = std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, old.port));
        tokio::net::TcpListener::bind(addr).await.unwrap();
        let id = old.world.id;
        let row = shared
            .store
            .call(move |store| store.worlds().get(id).unwrap());
        assert_eq!(row.await.unwrap(), None);
        server.shutdown().await;
    }

    /// With a store on disk, each fresh hub made on a thread of its own, the hub's renewals name
    /// it "hub" or "hub-2" while the expired one keeps the other, never one more number each time.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_hubs_renewals_keep_its_name() {
        use libretrv_frame::FramingKeys;

        let dir = tempfile::tempdir().unwrap();
        let server = crate::ServerBuilder::new(FramingKeys::new([1; 16], [2; 16]), "TEST-1")
            .store_path(dir.path().join("trvd.db"))
            .hub_entry(Arc::new(crate::HubEntry::synthetic(None).unwrap()))
            .world_lifetime(Some(Duration::from_secs(1)))
            .start()
            .await
            .unwrap();
        let shared = Arc::clone(&server.shared);
        let mut old = live_hub(&shared).await.unwrap();
        let mut names = Vec::new();
        for _ in 0..3 {
            tokio::time::sleep(Duration::from_millis(1100)).await;
            let fresh = live_hub(&shared).await.unwrap();
            assert_ne!(fresh.world.id, old.world.id);
            // trvd's own check ends the empty expired one.
            let mut waited = Duration::ZERO;
            while served(&shared, old.world.id).is_some() {
                assert!(waited < RUN_CHECK * 5, "the expired hub is still served");
                tokio::time::sleep(Duration::from_millis(100)).await;
                waited += Duration::from_millis(100);
            }
            names.push(fresh.world.name.clone());
            old = fresh;
        }
        assert!(
            names.iter().all(|name| name == "hub" || name == "hub-2"),
            "{names:?}"
        );
        server.shutdown().await;
    }

    /// An expired adventure world that a session was just sent to stays until that session has
    /// gone elsewhere, then ends.
    #[tokio::test]
    async fn an_expired_world_stays_while_a_player_is_on_the_way_to_it() {
        use libretrv_frame::FramingKeys;
        use libretrv_store::Actor;

        use crate::sessions::AccountInfo;

        let server = crate::ServerBuilder::new(FramingKeys::new([1; 16], [2; 16]), "TEST-1")
            .store(Store::open_in_memory().unwrap())
            .hub_entry(Arc::new(crate::HubEntry::synthetic(None).unwrap()))
            .world_lifetime(Some(Duration::from_secs(3600)))
            .start()
            .await
            .unwrap();
        let shared = Arc::clone(&server.shared);
        let made = serve_tier(&shared, ZoneLevel::NOVICE).await.unwrap();
        let world = made.world.id;
        let allow = |store: &mut Store| {
            let admin = Actor::Admin { uid: 1, pid: 1 };
            store
                .accounts()
                .allow(admin, "test-glyph-late", None)
                .unwrap()
                .id
        };
        let account = shared.store.call(allow).await.unwrap();
        // Logged in to it, not yet arrived.
        let glyph = 918_273_645_778;
        let claim = shared.registry.begin_login(glyph, 1).unwrap();
        let info = AccountInfo {
            id: account,
            label: None,
            ticket: None,
        };
        let assignment = Assignment {
            world,
            world_name: made.world.name.clone(),
        };
        let (session, _as_guard, _) = (shared.registry)
            .complete_login(claim, info, assignment)
            .unwrap();
        let expired = unix_now() + 7200;
        end_expired_worlds(&shared, expired).await;
        assert!(served(&shared, world).is_some(), "a player is on the way");
        shared.registry.end(&session, "gone elsewhere");
        end_expired_worlds(&shared, expired).await;
        assert!(served(&shared, world).is_none());
        server.shutdown().await;
    }

    /// The Shadow Tower's lobby, nobody in it or on the way for `world.idle_stop`, stops, its port
    /// freed, and its next visit serves the same world again; one a session is assigned to stays.
    #[tokio::test]
    async fn an_idle_lobby_stops_and_its_next_visit_serves_it_again() {
        use libretrv_frame::FramingKeys;

        let kits = crate::world::host::tests::one_room_kits();
        let idle = Duration::from_secs(600);
        let server = crate::ServerBuilder::new(FramingKeys::new([1; 16], [2; 16]), "TEST-1")
            .store(Store::open_in_memory().unwrap())
            .hub_entry(Arc::new(crate::HubEntry::synthetic(None).unwrap()))
            .tower(one_room_tower(&kits, 60))
            .world_idle_stop(Some(idle))
            .start()
            .await
            .unwrap();
        let shared = Arc::clone(&server.shared);
        let lobby = serve_lobby(&shared).await.unwrap();
        let (world, port) = (lobby.world.id, lobby.port);
        let mut empty = HashMap::new();
        let start = Instant::now();
        end_idle_worlds(&shared, &mut empty, start).await;
        end_idle_worlds(&shared, &mut empty, start + idle / 2).await;
        assert!(served(&shared, world).is_some(), "not idle long enough yet");
        end_idle_worlds(&shared, &mut empty, start + idle).await;
        assert!(served(&shared, world).is_none());
        let addr = std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, port));
        tokio::net::TcpListener::bind(addr).await.unwrap();
        let again = serve_lobby(&shared).await.unwrap();
        assert_eq!(again.world.id, world);
        let session = libretrv_world::SessionId(9);
        shared
            .worlds
            .entered(session, libretrv_store::AccountId(1), &again);
        end_idle_worlds(&shared, &mut empty, start + idle * 2).await;
        end_idle_worlds(&shared, &mut empty, start + idle * 4).await;
        assert!(served(&shared, world).is_some(), "a player is in it");
        server.shutdown().await;
    }

    /// An adventure world with a cleared lair stops idle; an admin's `world dungeon list` serves
    /// it again with the lair still cleared, it stops again, and `world tp` serves it again and
    /// sends a player there: the same world, its seed and its clear kept.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_admin_names_a_world_stopped_idle_and_gets_it_back_as_it_was() {
        use libretrv_admin::results::{DungeonList, WorldTravel};
        use libretrv_admin::{
            AccountRef, AdminBackend, Request, WorldParams, WorldRef, WorldTpParams,
        };
        use libretrv_frame::FramingKeys;
        use libretrv_store::Actor;
        use libretrv_world::dungeons::Spot;
        use libretrv_world::{EntityId, Rest, SessionId, Strike};

        use crate::sessions::AccountInfo;
        use crate::world::host::{Join, Seat, TickGate, outbox};
        use crate::world::net_event::MovementUpdate;

        let dir = tempfile::tempdir().unwrap();
        let idle = Duration::from_secs(600);
        // A store on disk, so that each world runs on a thread of its own.
        let server = crate::ServerBuilder::new(FramingKeys::new([1; 16], [2; 16]), "TEST-1")
            .store_path(dir.path().join("trvd.db"))
            .hub_entry(Arc::new(crate::HubEntry::synthetic(None).unwrap()))
            .dungeons(crate::world::host::tests::one_room_kits())
            // Its lair has a boss to strike: no spot draws Cursed Skulls in place of one.
            .world_content(crate::world::host::tests::without_skulls(
                crate::world::tables::placeholder(),
            ))
            .world_idle_stop(Some(idle))
            .start()
            .await
            .unwrap();
        let shared = Arc::clone(&server.shared);
        let admin = Actor::Admin { uid: 1, pid: 1 };
        let allow = move |store: &mut Store| {
            let fighter = store.accounts().allow(admin, "test-glyph-fighter", None);
            let traveller = store.accounts().allow(admin, "test-glyph-traveller", None);
            (fighter.unwrap().id, traveller.unwrap().id)
        };
        let (fighter, traveller) = shared.store.call(allow).await.unwrap();
        let adept = ZoneLevel::new(1).unwrap();
        let made = serve_tier(&shared, adept).await.unwrap();
        let (world, seed) = (made.world.id, made.world.seed);

        // A puppet beside the first lair's boss strikes until it falls, leaves, and the world
        // thinks on until nothing in it is busy.
        let clear = move |store: &mut Store, host: &mut WorldHost| {
            let session = SessionId(1);
            let join = Join {
                world,
                session,
                account: fighter,
                entity: EntityId(41),
                outbox: outbox().0,
                map: None,
                seat: Seat::Puppet { visible: true },
                embedded: Vec::new(),
                shown_name: None,
                clock: None,
                started: None,
            };
            host.join(store, join).unwrap();
            let instance = host.registry().instance(world).unwrap();
            let (_, lair) = instance.adventure_ground().unwrap().mapped_dungeons()[0].clone();
            let spots = lair.spots();
            let (_, boss) = *spots.iter().find(|(spot, _)| *spot == Spot::Boss).unwrap();
            let [x, y, z] = libretrv_world::dungeon_runs::stand(boss);
            let update = MovementUpdate {
                position: [x + 1.5, y, z],
                velocity: [0.0; 3],
                time: 1.0,
                interval: 0.2,
            };
            host.tick(TickGate::default().tick(session, &update).unwrap());
            let cleared = |host: &WorldHost| {
                let instance = host.registry().instance(world).unwrap();
                instance.dungeon_cleared(lair.origin)
            };
            let mut now = Instant::now();
            host.think(store, now);
            for _ in 0..5_000 {
                if cleared(host) {
                    break;
                }
                now += Duration::from_millis(10);
                host.strike(store, session, Strike::Ability, None, now);
                host.think(store, now);
            }
            assert!(cleared(host), "the boss lives");
            host.leave(store, session);
            let end = now + Duration::from_secs(600);
            while host.registry().rest(now) == Rest::Busy && now < end {
                now += Duration::from_secs(1);
                host.think(store, now);
            }
            (lair.origin, now)
        };
        let (lair, at) = made.host.call_world(clear).await.unwrap();

        // `empty` counts each world from the first check that finds it empty.
        let stop = async |at: Instant| {
            let mut empty = HashMap::new();
            end_idle_worlds(&shared, &mut empty, at).await;
            end_idle_worlds(&shared, &mut empty, at + idle).await;
            assert!(served(&shared, world).is_none(), "it stopped");
            assert!(shared.worlds.stopped(world));
        };
        stop(at).await;

        let backend = crate::admin::Backend::new(Arc::clone(&shared));
        let peer = libretrv_admin::Actor {
            uid: 1,
            gid: 1,
            pid: Some(1),
        };
        let named = WorldRef::Id(libretrv_admin::WorldId(u64::try_from(world.0).unwrap()));
        let list = async |backend: &crate::admin::Backend| {
            let asked = Request::WorldDungeons(WorldParams {
                world: named.clone(),
            });
            let listed = backend.handle(peer, asked).await.unwrap();
            let list: DungeonList = serde_json::from_value(listed).unwrap();
            assert_eq!(Some(list.world.seed.cast_signed()), seed);
            let kind = list.dungeons.iter().find(|dungeon| dungeon.origin == lair);
            kind.map(|dungeon| dungeon.kind.clone())
        };
        assert_eq!(list(&backend).await.as_deref(), Some("lair (cleared)"));
        let again = served(&shared, world).expect("served again for the list");
        assert_eq!(again.world.seed, seed);

        stop(at + idle * 4).await;
        // A player in the hub, its client loaded, sent there.
        let hub = shared.worlds.hub().unwrap();
        let glyph = 918_273_645_777;
        let claim = shared.registry.begin_login(glyph, 1).unwrap();
        let account = AccountInfo {
            id: traveller,
            label: None,
            ticket: None,
        };
        let assignment = Assignment {
            world: hub.world.id,
            world_name: hub.world.name.clone(),
        };
        let completed = shared.registry.complete_login(claim, account, assignment);
        let (session, _as_guard, resp1) = completed.unwrap();
        let _grant = (shared.registry)
            .world_login(glyph, hub.world.id, *resp1, 1, 1, None)
            .unwrap();
        session.set_loaded(true);
        let tp = Request::WorldTp(WorldTpParams {
            account: AccountRef::Id(libretrv_admin::AccountId(traveller.0.cast_unsigned())),
            world: named.clone(),
            position: None,
        });
        let travel = backend.handle(peer, tp).await.unwrap();
        let travel: WorldTravel = serde_json::from_value(travel).unwrap();
        assert!(travel.changed);
        assert_eq!(session.assignment().world, world);
        let again = served(&shared, world).expect("served again for the player");
        assert_eq!(again.world.seed, seed);
        assert_eq!(list(&backend).await.as_deref(), Some("lair (cleared)"));
        server.shutdown().await;
    }

    /// An admin's world command on a world stopped idle that has expired since is refused with
    /// that reason, and the world stays stopped rather than loaded where no port serves it.
    #[tokio::test]
    async fn an_admin_command_on_a_world_stopped_idle_and_expired_since_is_refused() {
        use libretrv_admin::{AdminBackend, AdminError, Request, WorldRef, WorldRegenParams};
        use libretrv_frame::FramingKeys;

        let (idle, lifetime) = (Duration::from_secs(600), Duration::from_secs(3));
        let server = crate::ServerBuilder::new(FramingKeys::new([1; 16], [2; 16]), "TEST-1")
            .store(Store::open_in_memory().unwrap())
            .hub_entry(Arc::new(crate::HubEntry::synthetic(None).unwrap()))
            .world_idle_stop(Some(idle))
            .world_lifetime(Some(lifetime))
            .start()
            .await
            .unwrap();
        let shared = Arc::clone(&server.shared);
        let world = serve_tier(&shared, ZoneLevel::NOVICE)
            .await
            .unwrap()
            .world
            .id;
        let (mut empty, now) = (HashMap::new(), Instant::now());
        end_idle_worlds(&shared, &mut empty, now).await;
        end_idle_worlds(&shared, &mut empty, now + idle).await;
        assert!(shared.worlds.stopped(world), "it stopped");
        tokio::time::sleep(lifetime + Duration::from_millis(100)).await;
        let backend = crate::admin::Backend::new(Arc::clone(&shared));
        let peer = libretrv_admin::Actor {
            uid: 1,
            gid: 1,
            pid: Some(1),
        };
        let regen = Request::WorldRegen(WorldRegenParams {
            world: WorldRef::Id(libretrv_admin::WorldId(u64::try_from(world.0).unwrap())),
            seed: None,
            confirm: true,
        });
        let refused = backend.handle(peer, regen).await.unwrap_err();
        assert_eq!(refused.code, AdminError::INVALID_STATE, "{refused:?}");
        assert!(refused.message.contains("has expired"), "{refused:?}");
        assert!(shared.worlds.stopped(world), "its keepsake is kept");
        server.shutdown().await;
    }

    /// trvd with a tower watches its runs itself: a run nobody entered, with a linger of 1 s,
    /// is gone within a few of its checks with no test calling [`end_idle_runs`].
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn trvd_ends_an_idle_run_on_its_own() {
        use libretrv_frame::FramingKeys;

        let kits = crate::world::host::tests::one_room_kits();
        let server = crate::ServerBuilder::new(FramingKeys::new([1; 16], [2; 16]), "TEST-1")
            .store(Store::open_in_memory().unwrap())
            .hub_entry(Arc::new(crate::HubEntry::synthetic(None).unwrap()))
            .tower(one_room_tower(&kits, 1))
            .start()
            .await
            .unwrap();
        let shared = Arc::clone(&server.shared);
        let kit = Arc::clone(&kits.list()[0]);
        let layout = libretrv_world::dungeons::assemble(&kit, 0).unwrap();
        let pads = Pads::new([(kit, layout)], kits.source().as_ref()).unwrap();
        let run = serve_run(&shared, pads, "run".to_owned(), None)
            .await
            .unwrap();
        let mut waited = Duration::ZERO;
        while served(&shared, run.world.id).is_some() {
            assert!(waited < RUN_CHECK * 5, "the run is still served");
            tokio::time::sleep(Duration::from_millis(100)).await;
            waited += Duration::from_millis(100);
        }
        server.shutdown().await;
    }

    #[test]
    fn the_hub_join_names_the_hub_alone() {
        let none = |_| None;
        assert_eq!(
            join_destination(&[int(0, 2)], Served::default(), none),
            Some(Destination::Hub)
        );
        assert_eq!(
            join_destination(&[int(0, 2), int(5, 0)], Served::default(), none),
            Some(Destination::Hub)
        );
        // The geode hub, served only with world.geode_hub, and the tutorial only with
        // world.tutorial.
        let geode_served = Served {
            geode: true,
            tutorial: false,
        };
        let geode = [int(0, 2), int(5, 1)];
        assert_eq!(join_destination(&geode, Served::default(), none), None);
        assert_eq!(
            join_destination(&geode, geode_served, none),
            Some(Destination::GeodeHub)
        );
        assert_eq!(
            join_destination(&[int(0, 5), int(5, -1)], geode_served, none),
            None
        );
        assert_eq!(join_destination(&[], geode_served, none), None);
        let tutorial = Served {
            geode: false,
            tutorial: true,
        };
        assert_eq!(
            join_destination(&[int(0, 5)], tutorial, none),
            Some(Destination::Tutorial)
        );
        // A club join names a club's world, or nothing trvd serves.
        let club = |world| (world == -7).then_some(ClubId(3));
        let join = |world| join_destination(&[int(0, 4), int(2, world)], Served::default(), club);
        assert_eq!(join(-7), Some(Destination::Club(ClubId(3))));
        assert_eq!(join(-8), None);
    }
}

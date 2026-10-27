//! The world change: a player goes from its world to another, as the official server moved S1's
//! player through a hub portal (docs/research/w1-world-change-and-atlas.md; docs/flows.md section
//! 7).
//!
//! What asks for one:
//!
//! - the atlas, on the AS: `SD_ATLAS_JOIN` for an adventure world of a tier (its item's id, which
//!   names the tier in troved's atlas, in field 0) and `SD_JOIN_WORLD {0: 2}` for the hub
//!   ([`atlas_destination`], [`join_destination`]);
//! - in a world other than the hub, the game menu's hub entry (`AssignToHubWorld`) and the
//!   recall (`ability_homeworld`) once it has channelled, both to the hub;
//! - an admin's `trovectl world tp`.
//!
//! [`change_world`] lets the atlas's join of a tier through only when the player's power rank
//! reaches the tier's, the rule by which the atlas locks it (refused with
//! [`protocol::WORLD_REQUIREMENTS_NOT_MET`], [`trove_world::Registry::tier_admission`]; an admin's
//! move is not asked). It finds the world, making the adventure world of a tier on its first visit
//! and serving it at once ([`trove_world::Registry::tier_world`], one world per tier), then: the
//! session's next world login goes there, its world connection sends `WORLD_TRANSFER` and closes
//! with its map data ([`crate::sessions::Registry::change_world`]; the player leaves its world as
//! at any close), and [`WORLD_INFO_AFTER_TRANSFER`] later its AS connection leaves the old world's
//! chat channels, joins the new world's and sends the new `NM_WORLD_INFO`
//! ([`protocol::world_change_notices`]). The client logs in to the new world with the session's
//! token. A change that cannot be carried out is refused with `NM_WORLD_INFO {0: code}`, the
//! player left where it is.

use std::sync::Arc;

use tracing::{info, warn};
use trove_codec::RawField;
use trove_codec::generated::exe_103_457 as wire;
use trove_store::WorldId;
use trove_world::worlds::{TierRefusal, ZoneLevel};

use crate::protocol::{self, WORLD_INFO_AFTER_TRANSFER};
use crate::server::Shared;
use crate::sessions::{Assignment, Session};
use crate::world::Instance;

/// Where a world change goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Destination {
    /// The hub.
    Hub,
    /// The adventure world of a tier, made on its first visit.
    Tier(ZoneLevel),
    /// A world served by id (an admin's `world.tp`).
    World(WorldId),
}

/// `SD_ATLAS_JOIN` field 0: the chosen item's id, `portalmapitem` f2 (FACT, the atlas's builder
/// `FUN_14016c8a0`, w1 section 3.1), which names a tier in troved's atlas
/// ([`crate::world::content::item_tier`]).
const ATLAS_ITEM: u32 = 0;

/// `SD_JOIN_WORLD` field 0: 2 for the atlas's hub items, 5 for its tutorial (FACT, w1 section 3.2).
const JOIN_KIND: u32 = 0;

/// `SD_JOIN_WORLD` field 0 of a hub item (FACT).
const JOIN_HUB: i128 = 2;

/// `SD_JOIN_WORLD` field 5: the item's portal data f28, 0 for the hub and 1 for the geode hub
/// (OBSERVED, the atlas of the capture of 2026-10-26).
const JOIN_PORTAL: u32 = 5;

/// The integer of field `num` among `fields`, if it is there and one.
fn int_field(fields: &[RawField], num: u32) -> Option<i128> {
    fields
        .iter()
        .find(|field| field.num == num)
        .and_then(|field| field.value.as_int())
}

/// Where an `SD_ATLAS_JOIN` of the inner fields `fields` goes: the adventure world of the tier
/// whose item of troved's atlas it names, or `None` for an id troved's atlas does not hold.
pub(crate) fn atlas_destination(fields: &[RawField]) -> Option<Destination> {
    let id = i64::try_from(int_field(fields, ATLAS_ITEM)?).ok()?;
    crate::world::content::item_tier(id).map(Destination::Tier)
}

/// Where an `SD_JOIN_WORLD` of the inner fields `fields` goes: the hub for the atlas's hub item,
/// `None` for the geode hub, the tutorial and anything else.
pub(crate) fn join_destination(fields: &[RawField]) -> Option<Destination> {
    let hub = int_field(fields, JOIN_KIND) == Some(JOIN_HUB)
        && int_field(fields, JOIN_PORTAL).unwrap_or(0) == 0;
    hub.then_some(Destination::Hub)
}

/// Whether `session`'s player may enter the adventure world of `tier`
/// ([`trove_world::Registry::tier_admission`]); `Err` holds the refusal's code: the tier's
/// requirements not met, or access denied when the player is in no world.
async fn admit(shared: &Shared, session: &Session, tier: ZoneLevel) -> Result<(), i32> {
    let account = session.account.id;
    let admission = shared
        .store
        .call_world(move |_, host| host.tier_admission(account, tier))
        .await
        .map_err(|gone| {
            warn!(%gone, "the world host is gone");
            protocol::WORLD_NOT_FOUND
        })?;
    admission.map_err(|refusal| {
        info!(session = session.id, %refusal, "the tier is locked to the player");
        match refusal {
            TierRefusal::PowerRank { .. } => protocol::WORLD_REQUIREMENTS_NOT_MET,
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

/// The served adventure world of `tier`.
fn served_tier(shared: &Shared, tier: ZoneLevel) -> Option<Arc<Instance>> {
    shared
        .worlds
        .all()
        .into_iter()
        .find(|instance| instance.world.tier == Some(tier.get()))
}

/// The adventure world of `tier`, served: the one troved serves, else the store's, made now when
/// the tier has none ([`trove_world::Registry::tier_world`]), on the next free world port.
/// `Err` holds the refusal's code.
async fn serve_tier(shared: &Arc<Shared>, tier: ZoneLevel) -> Result<Arc<Instance>, i32> {
    let worlds = &shared.worlds;
    let _creating = worlds.creation_lock().lock().await;
    // Another request may have made it while this one waited.
    if let Some(instance) = served_tier(shared, tier) {
        return Ok(instance);
    }
    let slot = worlds.next_slot().ok_or_else(|| {
        warn!(%tier, "no world port is free for the tier's world (world.port_count)");
        protocol::WORLD_FULL
    })?;
    let bound = worlds.bind(slot).await.map_err(|error| {
        warn!(%tier, %error, "cannot bind the tier world's port");
        protocol::WORLD_NOT_FOUND
    })?;
    let hosted = shared
        .store
        .call_world(move |store, host| host.serve_tier_world(store, tier))
        .await
        .map_err(|gone| {
            warn!(%gone, "the world host is gone");
            protocol::WORLD_NOT_FOUND
        })?
        .map_err(|error| {
            warn!(%tier, %error, "the tier's world cannot be served");
            protocol::WORLD_NOT_FOUND
        })?;
    let Some(spawn) = hosted.spawn else {
        warn!(%tier, "the tier's world was made but cannot be loaded");
        return Err(protocol::WORLD_NOT_FOUND);
    };
    let instance = worlds.start(
        shared,
        hosted.world,
        spawn,
        hosted.dungeon_map.as_deref(),
        slot,
        bound,
    );
    info!(world = %instance.world.id, %tier, port = instance.port, "the tier's world is served from its first visit");
    Ok(instance)
}

/// Moves `session`'s player to `to` (module docs). On a refusal its AS connection sends
/// `NM_WORLD_INFO {0: code}` and `Err` holds the code.
pub(crate) async fn change_world(
    shared: &Arc<Shared>,
    session: &Arc<Session>,
    to: Destination,
) -> Result<(), i32> {
    let result = change(shared, session, to).await;
    if let Err(code) = result {
        info!(session = session.id, ?to, code, "world change refused");
        refuse(session, code);
    }
    result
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
    let target = match to {
        Destination::Hub => shared.worlds.hub(),
        Destination::Tier(tier) => {
            admit(shared, session, tier).await?;
            match served_tier(shared, tier) {
                Some(instance) => Some(instance),
                None => Some(serve_tier(shared, tier).await?),
            }
        }
        Destination::World(world) => served(shared, world),
    }
    .ok_or(protocol::WORLD_NOT_FOUND)?;
    let from_kind = served(shared, session.assignment().world)
        .map_or(trove_store::WorldKind::Hub, |instance| instance.world.kind);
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
            protocol::WORLD_ACCESS_DENIED
        })?;
    let info = protocol::WorldInfo {
        host: shared.worlds.public_address().to_owned(),
        port: target.port,
        world_id: target.wire_world_id(),
        kind: target.world.kind,
    };
    let frames =
        protocol::world_change_notices(session.id, protocol::wire_world_id(left.world.0), &info);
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
/// join leaves out (FACT, w1 section 3.2).
pub(crate) fn request_fields(envelope: &wire::AuthSessionData) -> Option<Vec<RawField>> {
    envelope.body.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn int(num: u32, value: i64) -> RawField {
        RawField::int(num, value)
    }

    #[test]
    fn the_atlas_names_a_tier_by_its_items_id() {
        use crate::world::content::tier_item_id;

        // The Novice item (level 0, field 3 left out) and Uber 1's, as the client sends them.
        let novice = tier_item_id(ZoneLevel::NOVICE);
        assert_eq!(
            atlas_destination(&[int(0, novice), int(8, -1)]),
            Some(Destination::Tier(ZoneLevel::NOVICE))
        );
        let uber = ZoneLevel::new(4).unwrap();
        assert_eq!(
            atlas_destination(&[int(0, tier_item_id(uber)), int(3, 4), int(4, 4)]),
            Some(Destination::Tier(uber))
        );
        // The id names the tier, whatever the level says.
        assert_eq!(
            atlas_destination(&[int(0, novice), int(3, 6)]),
            Some(Destination::Tier(ZoneLevel::NOVICE))
        );
        // An id troved's atlas does not hold (the official atlas's, its hub item's), or none.
        assert_eq!(atlas_destination(&[int(0, -3)]), None);
        assert_eq!(
            atlas_destination(&[int(0, -19), int(3, 6), int(17, 1)]),
            None
        );
        assert_eq!(
            atlas_destination(&[int(0, crate::world::content::HUB_ITEM_ID)]),
            None
        );
        assert_eq!(atlas_destination(&[int(3, 4)]), None);
    }

    #[test]
    fn the_hub_join_names_the_hub_alone() {
        assert_eq!(join_destination(&[int(0, 2)]), Some(Destination::Hub));
        assert_eq!(
            join_destination(&[int(0, 2), int(5, 0)]),
            Some(Destination::Hub)
        );
        // The geode hub and the tutorial.
        assert_eq!(join_destination(&[int(0, 2), int(5, 1)]), None);
        assert_eq!(join_destination(&[int(0, 5), int(5, -1)]), None);
        assert_eq!(join_destination(&[]), None);
    }
}

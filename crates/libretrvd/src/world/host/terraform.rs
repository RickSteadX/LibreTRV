//! The world host's part of terraforming (`libretrv_world::terraform`; docs/flows.md
//! "Terraforming"), as the official server answered the owner's two (OBSERVED 2):
//!
//! - `SetZoneId (key)`: nothing on the world connection; the area's map columns, as they stand,
//!   in one burst on the map connection ([`WorldHost::set_zone_id`]).
//! - `StartZoneChange ()`, in one tick: `Cancel` on the terraformer to its player, then the whole
//!   world definition with the zone appended (`WORLD_004DBA16 {0 world, 2 definition}`) to every
//!   player of the world, then the terraformer used up; then the despawns of what stood in the
//!   zone, and the area's map columns made anew to whoever holds them
//!   ([`WorldHost::start_zone_change`]). No cost but the item, and no notice.
//!
//! Not served (ours): the zone's linked portal's `LinkedPortalService` delta (trvd serves no
//! linked portals), the item's take in two steps (trvd sends its usual take), and the official
//! delays (0.4 s before the despawns, 1.4 to 1.8 s before the columns): trvd sends each at once,
//! the columns as its ground pool makes them.
//!
//! A refusal ends the client's terraform mode with `Cancel` too (INFERRED), with its notice when
//! it has one ([`TerraformRefusal::notice`]).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use libretrv_codec::{Message, RawMessage};
use libretrv_store::{ItemRow, Store, WorldId};
use libretrv_world::club_world::ClubZone;
use libretrv_world::clubs::LogKind;
use libretrv_world::terraform::{TerraformRefusal, TerraformSite};
use libretrv_world::{GrantError, Outgoing, Registry, SessionId, WorldEvent};
use tracing::{debug, error, info, warn};

use super::{Delivery, WorldHost};
use crate::protocol::{self, messages as wire};
use crate::world::net_event;

/// How long a terraform's map columns the ground pool has not made yet still go to a player
/// ([`WorldHost::send_terraform_areas`]); ours. The official ones came within 4.3 s.
const AREA_WAIT: Duration = Duration::from_secs(30);

/// The most map columns of a terraform's area that go to a player at once (ours: a typical area,
/// 160 to 170 columns, in one burst as the official 132 came, within the map-data outbox at the
/// largest columns).
const AREA_BURST: usize = 200;

/// The terraformers' picks and their areas' map columns still to send.
#[derive(Debug, Default)]
pub(crate) struct Terraforms {
    /// Each player's pick, its last `SetZoneId`, which its `StartZoneChange` makes.
    picked: HashMap<SessionId, Picked>,
    /// The map columns of terraforms' areas still to send, each player's.
    areas: Vec<AreaSend>,
}

/// A player's pick: its terraformer and the zone's key.
#[derive(Debug, Clone, Copy)]
struct Picked {
    item: i64,
    key: u32,
}

/// Map columns of an area still to send to a player in a world, until a time.
#[derive(Debug)]
struct AreaSend {
    session: SessionId,
    world: WorldId,
    origins: Vec<[i32; 2]>,
    until: Instant,
}

/// What a terraform made, for the world's entry from now on.
#[derive(Debug)]
pub(crate) struct Terraformed {
    /// The world's terraformed zones now.
    pub(crate) zones: Vec<ClubZone>,
}

/// The world's terraformed zones, a club's world's (`crate::world::Instance`): none for any other.
pub(crate) fn terraformed_of(registry: &Registry, world: WorldId) -> Vec<ClubZone> {
    (registry.instance(world))
        .and_then(libretrv_world::Instance::club_template)
        .map(|template| template.terraformed.clone())
        .unwrap_or_default()
}

impl WorldHost {
    /// The player of `session` picked the zone `key` with its terraformer `item` of the container
    /// `container` (`SetZoneId`, module docs): the pick is kept for its `StartZoneChange`, and the
    /// area's map columns go to it.
    ///
    /// # Errors
    ///
    /// The refusal of the pick ([`Registry::terraform_site`]), its client told.
    pub(crate) fn set_zone_id(
        &mut self,
        session: SessionId,
        item: i64,
        container: u32,
        key: u32,
    ) -> Result<(), TerraformRefusal> {
        let site = match self.registry.terraform_site(session, item, key) {
            Ok(site) => site,
            Err(refusal) => {
                self.terraforms.picked.remove(&session);
                self.refuse_terraform(session, item, container, refusal);
                return Err(refusal);
            }
        };
        debug!(session = %session, key, columns = site.area.columns.len(), "a terraformer's zone picked");
        self.terraforms.picked.insert(session, Picked { item, key });
        self.queue_area(session, site.world, site.area.columns);
        Ok(())
    }

    /// The countdown of `session`'s player's terraform with its terraformer `item` of the
    /// container `container` ended (`StartZoneChange`, module docs): its pick is made, stored with
    /// the item's take in one commit. `None` when the store failed, the client told as for a
    /// refusal.
    ///
    /// # Errors
    ///
    /// The refusal of the terraform ([`Registry::terraform_site`]), its client told; a
    /// `StartZoneChange` without a pick of the item is `NoZone`.
    pub(crate) fn start_zone_change(
        &mut self,
        store: &mut Store,
        session: SessionId,
        item: i64,
        container: u32,
    ) -> Result<Option<Terraformed>, TerraformRefusal> {
        let picked = self.terraforms.picked.remove(&session);
        let site = (picked.filter(|picked| picked.item == item))
            .ok_or(TerraformRefusal::NoZone)
            .and_then(|picked| self.registry.terraform_site(session, item, picked.key));
        let site = match site {
            Ok(site) => site,
            Err(refusal) => {
                self.refuse_terraform(session, item, container, refusal);
                return Err(refusal);
            }
        };
        let now = Instant::now();
        let Some(take) = self.take_terraformer(store, &site) else {
            self.refuse_terraform(session, item, container, TerraformRefusal::NoTerraformer);
            return Err(TerraformRefusal::NoTerraformer);
        };
        let take = match take {
            Ok(events) => events,
            Err(failed) => {
                error!(world = %site.world, error = %failed, "a terraform could not be stored");
                self.deliver_frame(
                    session,
                    vec![self.cancel(session, item, container)],
                    Delivery::Reliable,
                );
                return Ok(None);
            }
        };
        let made = match self.registry.terraformed(store, &site, now) {
            Ok(made) => made,
            Err(failed) => {
                // Stored: the world's next load makes it.
                error!(world = %site.world, error = %failed, "a stored terraform could not be made");
                self.deliver_frame(
                    session,
                    vec![self.cancel(session, item, container)],
                    Delivery::Reliable,
                );
                self.route(take, None);
                return Ok(None);
            }
        };
        let likes = store.likes().count(site.world).unwrap_or_default();
        let zones = &made.template.terraformed;
        let definition = self.terraformed_definition(site.world, zones, likes, now);
        // In the official tick's order: `Cancel`, the definition, the item's take.
        let cancel = self.cancel(session, item, container);
        self.deliver_frame(
            session,
            std::iter::once(cancel).chain(definition.clone()).collect(),
            Delivery::Reliable,
        );
        for other in self
            .sessions_in(site.world)
            .into_iter()
            .filter(|&other| other != session)
        {
            self.deliver_frame(
                other,
                definition.iter().cloned().collect(),
                Delivery::Reliable,
            );
        }
        self.route(take, None);
        self.route(made.events, None);
        self.queue_area(session, site.world, site.area.columns.clone());
        for (holder, held) in made
            .holders
            .into_iter()
            .filter(|(holder, _)| *holder != session)
        {
            self.queue_area(holder, site.world, held);
        }
        let libretrv_world::zones::Hex { q, r } = site.area.hex;
        let (edits, objects) = made.removed;
        info!(world = %site.world, account = %site.account, q, r, objective = %site.objective, edits, objects, "a club's zone terraformed");
        // Its club's log: 11 WorldTerraformed by the player (OBSERVED 2: CLUB_STATE's entry
        // `{1: 11, 2: time, 3: the actor}`, 62 and 82 ms after the tick).
        let logged = LogKind::WorldTerraformed.at(self.registry.wall_ms(now));
        self.club_log(site.club, vec![logged.by(site.account)]);
        Ok(Some(Terraformed {
            zones: made.template.terraformed,
        }))
    }

    /// Takes `site`'s terraformer, its take and the terraform stored in one commit: the take's
    /// events, `None` when the player no longer holds it, or the store's error.
    fn take_terraformer(
        &mut self,
        store: &mut Store,
        site: &TerraformSite,
    ) -> Option<Result<Vec<Outgoing>, GrantError>> {
        let (kind, at) = site.item;
        let row = site.row();
        let starter = self.entry.starter_items();
        let commit = |store: &mut Store, filled: &[ItemRow], emptied: &[(u32, u32)]| {
            let stored =
                store
                    .worlds()
                    .terraform(site.world, site.account, &row, (filled, emptied));
            stored.map_err(|error| GrantError::World(error.into()))
        };
        match (self.registry).take_items_with(store, site.account, (kind, at, 1), &starter, commit)
        {
            Ok((change, ())) => Some(Ok(change.events)),
            Err(GrantError::Refused(_)) => None,
            Err(failed) => Some(Err(failed)),
        }
    }

    /// `WORLD_004DBA16 {0: the world, 2: its whole definition}` with its terraformed zones `zones`,
    /// its like count `likes` (`likes`) and its clock at `now` (module docs); none when the world
    /// is no live club's.
    pub(super) fn terraformed_definition(
        &self,
        world: WorldId,
        zones: &[ClubZone],
        likes: u32,
        now: Instant,
    ) -> Option<RawMessage> {
        let instance = self.registry.instance(world)?;
        let book = self
            .clubs
            .as_ref()?
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let shown = crate::clubs::club_shown(&book, instance.world(), zones)?;
        let id = protocol::wire_world_id(world.0);
        let spawn = super::block_of(instance.spawn());
        let definition = protocol::WorldDefinition::club(
            id,
            shown.club.0,
            shown.mode,
            shown.name,
            &shown.template,
            [spawn[0], spawn[2]],
        )
        .encode();
        let definition = protocol::with_world_likes(&definition, likes).unwrap_or(definition);
        let clock = self.clocks.get(&world).map(|clock| clock.time_at(now));
        let definition = match clock.and_then(|time| protocol::with_world_time(&definition, time)) {
            Some(clocked) => clocked,
            None => {
                warn!(world = %world, "a terraformed world's definition went without its clock");
                definition
            }
        };
        Some(
            wire::World004dba16 {
                unknown_0: Some(id),
                unknown_2: Some(definition.into()),
                ..Default::default()
            }
            .to_raw(),
        )
    }

    /// `ReceiveItemRPC [item, "Cancel", 169, ""]` on `session`'s player's terraformer `item` of the
    /// container `container`: the end of its client's terraform mode (OBSERVED 2).
    fn cancel(&self, session: SessionId, item: i64, container: u32) -> RawMessage {
        let own = self
            .members
            .get(&session)
            .map_or(0, |member| member.entity.0);
        let component = i64::from(net_event::TERRAFORMER_COMPONENT_ID);
        protocol::item_rpc_reply(own, container, item, net_event::CANCEL, component, &[])
    }

    /// A terraform refused (module docs): `Cancel`, then the refusal's notice when it has one.
    fn refuse_terraform(
        &mut self,
        session: SessionId,
        item: i64,
        container: u32,
        refusal: TerraformRefusal,
    ) {
        debug!(session = %session, %refusal, "a terraform refused");
        let mut frame = vec![self.cancel(session, item, container)];
        frame.extend(
            refusal
                .notice()
                .map(|key| protocol::clubs::club_notice(key, &[])),
        );
        self.deliver_frame(session, frame, Delivery::Reliable);
    }

    /// The players in `world`.
    pub(super) fn sessions_in(&self, world: WorldId) -> Vec<SessionId> {
        let mut sessions: Vec<SessionId> = (self.members.keys())
            .filter(|&&session| self.registry.world_of(session) == Some(world))
            .copied()
            .collect();
        sessions.sort_unstable();
        sessions
    }

    /// Queues `origins` of a terraform's area for `session`'s player in `world` for
    /// [`AREA_WAIT`], in place of what it still waited for there, and sends what is ready now.
    fn queue_area(&mut self, session: SessionId, world: WorldId, origins: Vec<[i32; 2]>) {
        let now = Instant::now();
        let areas = &mut self.terraforms.areas;
        areas.retain(|area| area.session != session || area.world != world);
        areas.push(AreaSend {
            session,
            world,
            origins,
            until: now + AREA_WAIT,
        });
        self.send_terraform_areas(now);
    }

    /// At a think, the map columns of terraforms' areas still to send (module docs): to each
    /// player with room in its map-data outbox, the columns its world's ground pool has made, at
    /// most [`AREA_BURST`], in one frame, then what stands in them. A player gone from the world, or past the wait, is
    /// sent no more of them.
    pub(super) fn send_terraform_areas(&mut self, now: Instant) {
        self.terraforms
            .picked
            .retain(|session, _| self.members.contains_key(session));
        let areas = std::mem::take(&mut self.terraforms.areas);
        let mut kept = Vec::new();
        for mut area in areas {
            if now >= area.until || self.registry.world_of(area.session) != Some(area.world) {
                continue;
            }
            if self.map_budget(area.session) > 0 {
                let mut burst: Vec<[i32; 2]> = area
                    .origins
                    .drain(..area.origins.len().min(AREA_BURST))
                    .collect();
                let events = self.registry.area_columns(area.session, &mut burst);
                area.origins.append(&mut burst);
                let (columns, shown): (Vec<Outgoing>, Vec<Outgoing>) = (events.into_iter())
                    .partition(|outgoing| matches!(outgoing.event, WorldEvent::ColumnsDue { .. }));
                if let Some(member) = self.members.get_mut(&area.session) {
                    let sent = columns.iter().map(|outgoing| match &outgoing.event {
                        WorldEvent::ColumnsDue { origins, .. } => origins.len(),
                        _ => 0,
                    });
                    member.streamed += sent.sum::<usize>() as u64;
                }
                self.route_joined(columns);
                self.route_joined(shown);
            }
            if !area.origins.is_empty() {
                kept.push(area);
            }
        }
        kept.append(&mut self.terraforms.areas);
        self.terraforms.areas = kept;
    }
}

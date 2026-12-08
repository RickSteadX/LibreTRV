//! The hub's club portals (data/club_hq.yaml; `crate::club_hq`), the plan's decision 11: the hub
//! entry's "Currently Active NPC" portals (`placeable/portal/activenpc_interactive`, 0x134 type 7)
//! lead to the top clubs of board 1100 and to the club world with the most players now.
//!
//! - **Picks.** Every `refresh_s` the host looks again ([`WorldHost::follow_club_hq`]): a `board`
//!   portal gets the best club of board 1100 ([`WorldHost::club_ranked`]) an earlier one does not
//!   lead to, then the clubs the board does not rank by id; the `trending` portal the club world
//!   with the most players ([`WorldHost::set_club_players`]), else the board's best. A club opted
//!   out of the Club HQ portals (`SetAllowInClubHQ`, FACT) or a vault club, whose world takes its
//!   members alone, is never picked.
//! - **Shown.** A portal's 0x134 f10 is its club world's id and f11 its name, as the official hub
//!   carried them (OBSERVED, the October hub), which the client shows as "Currently Active NPC -
//!   {f11}" and "Press [HK:Loot] to enter this world.", and with no world "Add an NPC to your club
//!   to appear here!" (FACT `FUN_1407cffc0`, `FUN_14038d290`). The spawns are the entry's, the same
//!   for every player, so each player in play in a hub gets the picks its spawns do not show as an
//!   update of the portals' 0x134 ([`WorldHost::club_hq_entered`]), and every such player a change
//!   at the look that finds it. No capture holds an update of a 0x134 (OBSERVED); that the client
//!   reads f10 and f11 from one is INFERRED from the component's reader (FACT `FUN_1407d0840`).
//! - **Use.** A begin on a portal that leads somewhere is ENTER CLUB of its club
//!   (`crate::travel`'s `Destination::Club`): the club's world, served on its first entry, the
//!   club's blocks and the world's room applied.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use std::time::Instant;

use libretrv_codec::RawMessage;
use libretrv_entity::{Body, UpdateBuilder, Val};
use libretrv_store::{Store, WorldId, WorldKind};
use libretrv_world::SessionId;
use libretrv_world::clubs::{Club, ClubId, ClubType};
use tracing::{debug, error, info};

use super::{Delivery, WorldHost};
use crate::club_hq::{Pick, data};
use crate::protocol;
use crate::world::content::{spawn_components, spawn_position, spawn_prefab};
use libretrv_codec::generated::exe_103_457 as wire;

/// What the host keeps of the club portals.
#[derive(Debug, Default)]
pub(super) struct ClubHq {
    /// The players in each club's world, as `crate::club_hq::serve` last told.
    players: Vec<(ClubId, usize)>,
    /// What each hub's portals lead to as its players were shown, in the order of
    /// [`WorldHost::club_portals`].
    shown: HashMap<WorldId, Vec<Option<Target>>>,
    /// When the next look is due; `None` before the first.
    next: Option<Instant>,
    /// The sessions in play in a hub, shown the picks.
    told: HashSet<SessionId>,
    /// The hub entry's club portals, read at their first use ([`WorldHost::club_portals`]).
    portals: OnceLock<Vec<Portal>>,
}

/// Where a club portal leads.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Target {
    club: ClubId,
    /// Its world's id on the wire.
    world: i64,
    /// Its world's name.
    name: String,
}

/// What a portal's 0x134 shows: f10, the world's wire id (0 for none), and f11, its name.
type Label = (i64, String);

/// The label of a portal that leads to `target`, or nowhere.
fn label_of(target: Option<&Target>) -> Label {
    target.map_or_else(Label::default, |target| (target.world, target.name.clone()))
}

/// A club portal of the hub entry.
#[derive(Debug, Clone)]
struct Portal {
    entity: u64,
    /// What the entry's spawn of it shows.
    spawned: Label,
}

/// Whether `club` may be led to (module docs).
fn eligible(club: &Club) -> bool {
    !club.hq_opt_out && club.kind != ClubType::Storage
}

/// What the spawn shows in its 0x134 (the October hub's carried a club, OBSERVED).
fn spawned_label(spawn: &wire::WorldSpawnEntity) -> Label {
    let components = spawn_components(spawn);
    let placed = (components.iter()).find(|c| c.wire() == protocol::PLACED_OBJECT_COMPONENT);
    let world = match placed.and_then(|placed| placed.field(10)) {
        Some(Val::I64(world)) => world,
        _ => 0,
    };
    let name = match placed.and_then(|placed| placed.field(11)) {
        Some(Val::Str(name)) => name,
        _ => String::new(),
    };
    (world, name)
}

/// The update of the portal `entity`'s 0x134 to show `label`.
fn update(entity: u64, (world, name): Label) -> Option<RawMessage> {
    let mut placed = Body::new(protocol::PLACED_OBJECT_COMPONENT).ok()?;
    placed
        .set(10, Val::I64(world))
        .ok()?
        .set(11, Val::Str(name))
        .ok()?;
    let mut run = UpdateBuilder::new();
    run.push(&placed);
    Some(protocol::entity_update(entity, &[run.bytes()]))
}

impl WorldHost {
    /// The players in each club's world now (`crate::club_hq::serve`).
    pub(crate) fn set_club_players(&mut self, players: Vec<(ClubId, usize)>) {
        self.club_hq.players = players;
    }

    /// The hub entry's club portals, the one of the highest x first, as many as
    /// data/club_hq.yaml picks for; the entry's spawns read once.
    fn club_portals(&self) -> &[Portal] {
        self.club_hq.portals.get_or_init(|| {
            let prefab = &data().prefab;
            let mut portals: Vec<(Portal, [f32; 3])> = (self.entry.spawn_burst())
                .filter(|spawn| {
                    spawn_prefab(spawn).is_some_and(|path| path.trim_start_matches('!') == prefab)
                })
                .filter_map(|spawn| {
                    let entity = spawn.entity_id?;
                    let spawned = spawned_label(spawn);
                    Some((Portal { entity, spawned }, spawn_position(spawn)?))
                })
                .collect();
            portals.sort_by(|(_, a), (_, b)| b[0].total_cmp(&a[0]).then(b[2].total_cmp(&a[2])));
            let portals = portals.into_iter().map(|(portal, _)| portal);
            portals.take(data().picks.len()).collect()
        })
    }

    /// What each of [`WorldHost::club_portals`] leads to now (module docs).
    fn club_picks(&mut self, store: &mut Store) -> Vec<Option<Target>> {
        let picks = &data().picks;
        let Some(clubs) = self.clubs.clone() else {
            return vec![None; picks.len()];
        };
        let ranked = self.club_ranked(store).unwrap_or_else(|error| {
            error!(%error, "board 1100 could not be read for the club portals");
            Vec::new()
        });
        let book = clubs
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let target = |id: ClubId| {
            let club = book.club(id).filter(|club| eligible(club))?;
            Some(Target {
                club: id,
                world: protocol::wire_world_id(club.world.0),
                name: club.world_name().to_owned(),
            })
        };
        let mut board: Vec<Target> = (ranked.iter())
            .filter_map(|row| target(ClubId(row.id)))
            .collect();
        let unranked = (book.clubs().map(|club| club.id))
            .filter(|id| board.iter().all(|shown| shown.club != *id))
            .collect::<std::collections::BTreeSet<_>>();
        board.extend(unranked.into_iter().filter_map(target));
        let busiest = (self.club_hq.players.iter())
            .filter(|(id, players)| *players > 0 && target(*id).is_some())
            .max_by(|(a, x), (b, y)| x.cmp(y).then(b.cmp(a)));
        let trending = busiest
            .and_then(|(id, _)| target(*id))
            .or_else(|| board.first().cloned());
        let mut boards = board.into_iter();
        (picks.iter())
            .map(|pick| match pick {
                Pick::Board => boards.next(),
                Pick::Trending => trending.clone(),
            })
            .collect()
    }

    /// Every `refresh_s`, the club portals looked at again, and each hub's players in play shown
    /// what changed (module docs).
    pub(super) fn follow_club_hq(&mut self, store: &mut Store, now: Instant) {
        if !data().on || self.club_hq.next.is_some_and(|next| now < next) {
            return;
        }
        let hubs: Vec<WorldId> = (self.registry.instances())
            .filter(|instance| instance.kind() == WorldKind::Hub)
            .map(|instance| instance.id())
            .collect();
        if hubs.is_empty() {
            return;
        }
        self.club_hq.next = Some(now + data().refresh());
        let portals = self.club_portals().to_vec();
        if portals.is_empty() {
            return;
        }
        let picks = self.club_picks(store);
        self.club_hq.shown.retain(|world, _| hubs.contains(world));
        for hub in hubs {
            let before = (self.club_hq.shown.get(&hub))
                .map_or_else(|| vec![None; picks.len()], Clone::clone);
            if before == picks {
                continue;
            }
            info!(world = %hub, "the hub's club portals lead elsewhere now");
            let changed: Vec<RawMessage> = (portals.iter().zip(&picks).zip(&before))
                .filter(|((_, now), was)| now != was)
                .filter_map(|((portal, now), _)| update(portal.entity, label_of(now.as_ref())))
                .collect();
            self.club_hq.shown.insert(hub, picks.clone());
            let told: Vec<SessionId> = (self.club_hq.told.iter().copied())
                .filter(|&session| self.registry.world_of(session) == Some(hub))
                .collect();
            for session in told {
                self.deliver_frame(session, changed.clone(), Delivery::Reliable);
            }
        }
        let members = &self.members;
        (self.club_hq.told).retain(|session| members.contains_key(session));
    }

    /// `session`'s player is in play in a hub: the club portals' picks its entry's spawns do not
    /// show already, shown it in one frame, an empty one too, which clears the club a spawn may
    /// carry (module docs).
    pub(super) fn club_hq_entered(&mut self, session: SessionId) {
        let world = self.registry.world_of(session);
        let instance = world.and_then(|world| self.registry.instance(world));
        let Some(hub) = instance
            .filter(|i| i.kind() == WorldKind::Hub)
            .map(|i| i.id())
        else {
            return;
        };
        if !data().on || self.is_puppet(session) {
            return;
        }
        self.club_hq.told.insert(session);
        let picks = self.club_hq.shown.get(&hub);
        let frame: Vec<RawMessage> = (self.club_portals().iter().enumerate())
            .filter_map(|(at, portal)| {
                let pick = picks
                    .and_then(|picks| picks.get(at))
                    .and_then(Option::as_ref);
                let label = label_of(pick);
                (label != portal.spawned).then(|| update(portal.entity, label))?
            })
            .collect();
        if !frame.is_empty() {
            self.deliver_frame(session, frame, Delivery::Reliable);
        }
    }

    /// Where a begin on `subject` takes `session`'s player when it is a club portal of its hub
    /// that leads somewhere: the club's world (module docs).
    pub(super) fn club_hq_portal(
        &self,
        session: SessionId,
        subject: i64,
    ) -> Option<crate::travel::Destination> {
        let subject = u64::try_from(subject).ok()?;
        let at = (self.club_portals().iter()).position(|portal| portal.entity == subject)?;
        let hub = self.registry.world_of(session)?;
        let target = self.club_hq.shown.get(&hub)?.get(at)?.as_ref()?;
        debug!(session = %session, "through a club portal of the hub");
        Some(crate::travel::Destination::Club(target.club))
    }
}

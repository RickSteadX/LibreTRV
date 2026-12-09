//! The world host's map data: the entry's map data, the map columns it streams and sends again
//! after a protection switch, and the cells it shows the players.
//!
//! # Map streaming
//!
//! With [`MapStream`] given at [`WorldHost::start`], every column the host sends is the hub's
//! instance's ([`libretrv_world::Instance::column`]), the world's edits baked in. libretrv-world decides
//! which columns go to whom ([`Registry::columns_due`]); the host gives it no budget while the
//! map-data outbox is past [`MAP_STREAM_LOW_WATER_BYTES`] or [`MAP_STREAM_LOW_WATER_FRAMES`]. The
//! radius follows the client's draw distance, and a held column is forgotten only once the client
//! may have dropped it ([`libretrv_world::stream`]); it goes again when it comes back. The host
//! asks with every movement update and, while a player's columns still wait (the ground pool had
//! not made them, or the pacing or its outbox held them back), at every think.
//!
//! # The protection switch
//!
//! Each world has a protection switch ([`WorldHost::set_protection`],
//! [`Registry::set_protection`]). For the hub with columns of its own it picks the variant of every
//! column trvd sends, protected or open, and a change sends every column each player holds again
//! ([`Registry::resend_due`]).
//!
//! # Teleports
//!
//! Every `TeleportTo` the host sends a player's own client (an admin's `world.tp`, a dungeon's
//! portal, the hub's recall, a respawn, a knockout, a void rescue, a coin game's spawn) is
//! followed at once by the destination's columns the player lacks, at most
//! [`libretrv_world::stream::TELEPORT_BURST`], whatever the pacing, as the official server
//! sent them ([`WorldHost::send_burst`], [`Registry::teleport_burst`]). Columns the ground pool
//! has not made yet go at the thinks after, as it makes them, for [`BURST_WAIT`].
//!
//! # A column the client lacks
//!
//! The client asks for a column within its view that it does not hold while it holds the four
//! beside it, 2.5 s after it saw the gap and again while the gap lasts (`WORLD_COLUMN_REQUEST`
//! on the world connection, FACT, docs/research/protocol-map/world.md section 2.4). A column
//! libretrv-world says the player holds goes to it again, ahead of a protection switch's re-send,
//! the way those go ([`WorldHost::column_requested`]); one it does not hold is streaming's.

use std::collections::BTreeMap;
use std::time::Instant;

use libretrv_codec::RawMessage;
use libretrv_content::kiwi::Cell;
use libretrv_store::{Actor, Store, WorldId, WorldKind};
use libretrv_world::{BlockPos, EntityId, Outgoing, SessionId, WorldError, WorldEvent};
use tracing::{debug, info, trace, warn};

use super::{Delivery, MAP_OUTBOX_BYTES, MAP_OUTBOX_FRAMES, WorldHost};
use crate::protocol;
use crate::world::build;
use crate::world::columns::{self, BlockEntities, MapStreamSettings};

/// Map streaming sends columns to a player only while its map-data outbox holds fewer bytes than
/// this (a quarter of [`MAP_OUTBOX_BYTES`]) ...
pub(crate) const MAP_STREAM_LOW_WATER_BYTES: usize = MAP_OUTBOX_BYTES / 4;

/// ... and has at least this many frames free (half of [`MAP_OUTBOX_FRAMES`]); ours. The rest
/// stays for block changes and the like.
pub(crate) const MAP_STREAM_LOW_WATER_FRAMES: usize = MAP_OUTBOX_FRAMES / 2;

/// The hub's map columns for [`WorldHost::start`] (module docs): the hub's terrain, the cells
/// block edits put back, and map streaming when it is on.
#[derive(Clone)]
pub(crate) struct MapStream {
    /// The hub's terrain as libretrv-world's model of its columns: the entry's, the captured ones
    /// past them and the flat one beyond.
    pub(crate) terrain: libretrv_world::ColumnTerrain,
    /// The columns' block-entity updates, which the model does not hold and every message of
    /// their column carries ([`columns::block_entity_overrides`]).
    pub(crate) block_entities: columns::BlockEntities,
    /// The radius; `None` streams nothing past the entry's columns.
    pub(crate) settings: Option<MapStreamSettings>,
    /// The objects the hub places: the plaza blueprint's markers no spawn of the entry took
    /// (`crate::world::columns::stand_on_plaza`).
    pub(crate) objects: Vec<libretrv_world::ObjectSpec>,
}

/// How long a teleport's columns the ground pool had not made yet still go at once, as it makes
/// them ([`WorldHost::send_burst`]); ours. Past it the stream sends the rest at its pace.
pub(crate) const BURST_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

/// A teleport's columns still to go at once ([`WorldHost::send_burst`]).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Burst {
    /// Where the player was sent.
    to: [f32; 3],
    /// How many more columns go at once.
    left: usize,
    /// Until when.
    until: Instant,
}

/// Whether map streaming may send a player columns now ([`WorldHost::stream_turn`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Turn {
    /// Paced out: held after its join, or within the period after its last batch.
    Paced,
    /// Its map-data outbox is past the streaming low-water marks, or it has none.
    Full,
    /// At most this many columns.
    Open(usize),
}

/// The forms libretrv-world's garden plant events go out in ([`WorldHost::plant_changes`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PlantForm {
    /// A sweep's rolls and withers (`PlantsChanged`): the bodies alone, then the stages (ours).
    Bodies,
    /// A harvest (`PlantsHarvested`): the cells with their bodies, then the stages (the cell
    /// ours).
    Harvest,
    /// A water (`PlantsWatered`): per chunk the stages first, then one change of the cells with
    /// their bodies, all in one map frame (OBSERVED once in the 103-463 water capture: 6 stages,
    /// then one change of 6 cells and 6 bodies; per chunk INFERRED).
    Water,
}

/// How many map columns `events` send, and whether the last of them go out opened, for the logs;
/// `None` when they send none.
fn columns_in(events: &[Outgoing]) -> Option<(usize, bool)> {
    let mut sent = (0, false);
    for outgoing in events {
        if let WorldEvent::ColumnsDue { origins, open } = &outgoing.event {
            sent.0 += origins.len();
            sent.1 = *open;
        }
    }
    (sent.0 > 0).then_some(sent)
}

/// Where `event` sends the player whose entity is `own` by a `TeleportTo` to its own client, when
/// it does: the encode table's `Knockout`, `PlayerRespawned` (not a raise) and `PlayerTaken` rows,
/// and a delve's `TeleportTo` (a checkpoint's, a portal's, a laggard's).
pub(super) fn teleport_of(event: &WorldEvent, own: EntityId) -> Option<[f32; 3]> {
    use libretrv_world::delves::events::{DelveEvent, Part};
    use libretrv_world::delves::path::PathPart;
    match event {
        WorldEvent::Delve(DelveEvent::Net {
            entity,
            part: Part::Path(PathPart::TeleportTo { at, .. }),
        }) if *entity == own => Some(*at),
        WorldEvent::Knockout { victim, spawn, .. } if *victim == own => Some(spawn.to_array()),
        WorldEvent::PlayerRespawned {
            entity,
            spawn,
            raised: false,
            ..
        }
        | WorldEvent::PlayerTaken { entity, spawn }
            if *entity == own =>
        {
            Some(spawn.to_array())
        }
        _ => None,
    }
}

/// The `WORLD_MAP_DATA` of the column at `origin` as `instance` sends it now, in the variant
/// `open` names, the world's edits inside it baked in; `None`, and a warning, when it does not
/// encode or the world has no columns.
pub(super) fn column_message(
    instance: &libretrv_world::Instance,
    block_entities: &BlockEntities,
    origin: [i32; 2],
    open: bool,
) -> Option<RawMessage> {
    match instance.column(origin, open)? {
        Ok(column) => {
            let updates = columns::block_entities_at(block_entities, origin);
            Some(protocol::encoded_column_with(&column, updates))
        }
        Err(error) => {
            warn!(%error, "a map column does not encode; it is not sent");
            None
        }
    }
}

impl WorldHost {
    /// Whether the official protection of `world` holds: the switch libretrv-world holds in force for
    /// the world ([`Registry::set_protection`]); on for a world not loaded.
    pub(crate) fn protection(&self, world: WorldId) -> bool {
        self.registry
            .instance(world)
            .is_none_or(|instance| instance.world().protection)
    }

    /// The hub logins go to when the hubs' terrain is the entry's map columns, and whether its
    /// protection holds; `None` when the hubs have no columns of their own.
    pub(crate) fn column_world(&self) -> Option<(WorldId, bool)> {
        let hub = self.registry.hub().filter(|_| self.hub_columns)?;
        Some((hub, self.protection(hub)))
    }

    /// Whether `world` is a hub whose terrain is the entry's map columns: its map-data connections
    /// ask the host for the entry's map data ([`WorldHost::entry_map_data`]).
    pub(crate) fn column_hub(&self, world: WorldId) -> bool {
        self.hub_columns
            && self
                .registry
                .instance(world)
                .is_some_and(|instance| instance.kind() == WorldKind::Hub)
    }

    /// Turns the official protection of `world` on or off ([`Registry::set_protection`]): stored
    /// first (audited as `world.protection` with `note`), then in force, and the hub's players get
    /// their columns again ([`Registry::resend_due`]). Returns whether it changed.
    pub(crate) fn set_protection(
        &mut self,
        store: &mut Store,
        actor: Actor,
        world: WorldId,
        on: bool,
        note: Option<&str>,
    ) -> Result<bool, WorldError> {
        let switch = self
            .registry
            .set_protection(store, actor, world, on, note)?;
        if !self.column_hub(world) {
            return Ok(switch.changed);
        }
        let players = switch.resend.len();
        for session in switch.resend {
            self.send_resent(session);
        }
        if switch.changed {
            info!(
                world = %world,
                on,
                players,
                "the hub's protection switched; its players get their map columns again"
            );
        }
        Ok(switch.changed)
    }

    /// The hub entry's map data for the map-data connection of `entity`'s player in `world`, which
    /// sends it before the player joins: each of the entry's own columns in the variant in force,
    /// which libretrv-world records for the join ([`Registry::entry_columns`]).
    pub(crate) fn entry_map_data(
        &mut self,
        world: WorldId,
        entity: EntityId,
        messages: Vec<RawMessage>,
    ) -> Vec<RawMessage> {
        let Some(open) = self.registry.entry_columns(world, entity) else {
            return messages;
        };
        let Some(instance) = self.registry.instance(world) else {
            return messages;
        };
        let Some(terrain) = instance.column_terrain() else {
            return messages;
        };
        if open {
            debug!("the hub's protection is off: its entry columns go out opened");
        }
        let encode = |origin| instance.entry_column(origin, open);
        columns::entry_map_data(
            terrain,
            encode,
            self.block_entities_of(world),
            open,
            messages,
        )
    }

    /// How many map columns the player of `session` may be sent now, the host's flow control:
    /// [`columns::COLUMNS_PER_FRAME`] while its map-data outbox is below the
    /// streaming low-water marks, none while it is above them or without a map-data connection.
    pub(super) fn map_budget(&self, session: SessionId) -> usize {
        let room = self
            .members
            .get(&session)
            .and_then(|member| member.map.as_ref())
            .is_some_and(|map| map.below(MAP_STREAM_LOW_WATER_FRAMES, MAP_STREAM_LOW_WATER_BYTES));
        if room { columns::COLUMNS_PER_FRAME } else { 0 }
    }

    /// Sends the player of `session` the next columns libretrv-world queued for it after a
    /// protection switch ([`Registry::resend_due`]), as many as its map-data outbox has room for.
    pub(super) fn send_resent(&mut self, session: SessionId) {
        let budget = self.map_budget(session);
        let events = self.registry.resend_due(session, budget);
        if let Some(sent) = columns_in(&events) {
            trace!(
                session = %session,
                columns = sent.0,
                open = sent.1,
                "map columns sent again after a protection switch"
            );
        }
        self.route_columns(events);
    }

    /// Routes `events`, columns libretrv-world has due and what stands in them: the columns first, as
    /// they go, then the plots and placed objects in them joined ([`WorldHost::route_joined`]),
    /// so that a full garden's upkeep entities take few of the player's world frames.
    fn route_columns(&mut self, events: Vec<Outgoing>) {
        let (columns, shown): (Vec<Outgoing>, Vec<Outgoing>) = (events.into_iter())
            .partition(|outgoing| matches!(outgoing.event, WorldEvent::ColumnsDue { .. }));
        self.route(columns, None);
        self.route_joined(shown);
    }

    /// The player of `session` was sent `TeleportTo (to)` (module docs, "Teleports"): the
    /// columns around `to` it lacks go to it at once, in one frame, whatever the pacing, and
    /// those the ground pool has not made yet at the thinks after, as it makes them, for
    /// [`BURST_WAIT`] ([`WorldHost::send_bursts`]).
    pub(crate) fn send_burst(&mut self, session: SessionId, to: [f32; 3]) {
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        member.burst = Some(Burst {
            to,
            left: libretrv_world::stream::TELEPORT_BURST,
            until: Instant::now() + BURST_WAIT,
        });
        self.burst_due(session, Instant::now());
    }

    /// At a think, the columns of the teleports still waiting for the ground pool
    /// ([`WorldHost::send_burst`]).
    pub(super) fn send_bursts(&mut self) {
        let now = Instant::now();
        let mut waiting: Vec<SessionId> = (self.members.iter())
            .filter(|(_, member)| member.burst.is_some())
            .map(|(&session, _)| session)
            .collect();
        waiting.sort_unstable();
        for session in waiting {
            self.burst_due(session, now);
        }
    }

    /// What of `session`'s player's teleport burst goes at `now`: the ready columns of what it
    /// still lacks of the burst, in one frame; none while its map-data outbox is past the
    /// streaming low-water marks. The burst ends once the pool is making none of it, or past its
    /// time. The stream's next batch waits its period after them.
    fn burst_due(&mut self, session: SessionId, now: Instant) {
        let Some(burst) = self.members.get(&session).and_then(|member| member.burst) else {
            return;
        };
        if now >= burst.until {
            if let Some(member) = self.members.get_mut(&session) {
                member.burst = None;
            }
            return;
        }
        if self.map_budget(session) == 0 {
            return;
        }
        let to = libretrv_world::Position::new(burst.to[0], burst.to[1], burst.to[2]);
        let (events, making) = self.registry.teleport_burst(session, to, burst.left);
        let sent = columns_in(&events).map_or(0, |(columns, _)| columns);
        if let Some(member) = self.members.get_mut(&session) {
            let left = burst.left.saturating_sub(sent);
            member.burst = (making && left > 0).then_some(Burst { left, ..burst });
            if sent > 0 {
                debug!(session = %session, columns = sent, left, "a teleport's map columns sent at once");
                member.streamed_at = Some(now);
                member.streamed += sent as u64;
            }
        }
        // The columns in one frame, as the official burst came; then what stands in them.
        let (columns, shown): (Vec<Outgoing>, Vec<Outgoing>) = (events.into_iter())
            .partition(|outgoing| matches!(outgoing.event, WorldEvent::ColumnsDue { .. }));
        self.route_joined(columns);
        self.route_joined(shown);
    }

    /// The client of `session`'s player lacks the map column at `origin` (`WORLD_COLUMN_REQUEST`,
    /// module docs): one libretrv-world says it holds goes to it again
    /// ([`Registry::column_requested`]).
    pub(crate) fn column_requested(&mut self, session: SessionId, origin: [i32; 2]) {
        // Counted only: libretrv-world keeps no time a column was sent.
        if self.registry.column_requested(session, origin) {
            debug!(session = %session, "the client lacks a map column it was sent; it goes again");
            self.count_desync("column_resent");
            self.send_resent(session);
        } else {
            trace!(session = %session, "the client asked for a map column it does not hold; ignored");
            self.count_desync("column_unknown");
        }
    }

    /// The client of `entity`'s player in `world` reported its draw distance, `draw` blocks
    /// ([`Registry::set_draw_distance`]): a player in the world gets the new ring, or forgets
    /// the columns its client drops, at once.
    pub(crate) fn draw_distance(&mut self, world: WorldId, entity: EntityId, draw: u32) {
        self.registry.set_draw_distance(world, entity, draw);
        if let Some(&session) = self.by_entity.get(&entity) {
            self.send_streamed(session);
        }
    }

    /// Whether map streaming may send the player of `session` columns at `now`, paced as the
    /// official server paced its columns ([`columns::StreamPacing`]; faster streaming crashed the
    /// real client) and as its map-data outbox has room ([`WorldHost::map_budget`]); `None` for no
    /// member.
    fn stream_turn(&self, session: SessionId, now: Instant) -> Option<Turn> {
        let pacing = self.stream_pacing;
        let member = self.members.get(&session)?;
        let held = now.saturating_duration_since(member.joined) < pacing.hold;
        let early = member
            .streamed_at
            .is_some_and(|at| now.saturating_duration_since(at) < pacing.period);
        Some(if held || early {
            Turn::Paced
        } else if self.map_budget(session) == 0 {
            Turn::Full
        } else {
            Turn::Open(pacing.batch)
        })
    }

    /// Sends the player of `session` what map streaming has due for it now
    /// ([`Registry::columns_due`]), as its turn allows ([`WorldHost::stream_turn`]). Called with
    /// every movement update: a call out of turn still forgets the columns the client may have
    /// dropped (budget 0), so that no position goes unseen ([`libretrv_world::stream`]).
    pub(super) fn send_streamed(&mut self, session: SessionId) {
        let now = Instant::now();
        let Some(turn) = self.stream_turn(session, now) else {
            return;
        };
        if turn == Turn::Full
            && let Some(member) = self.members.get_mut(&session)
        {
            member.held_back += u64::from(member.map.is_some());
        }
        let budget = match turn {
            Turn::Open(batch) => batch,
            Turn::Paced | Turn::Full => 0,
        };
        let events = self.registry.columns_due(session, budget);
        if let Some((columns, _)) = columns_in(&events) {
            trace!(session = %session, columns, "map columns streamed");
            if let Some(member) = self.members.get_mut(&session) {
                member.streamed_at = Some(now);
                member.streamed += columns as u64;
            }
        }
        self.route_columns(events);
    }

    /// At a think, streams to every player whose turn it is and whose columns still wait
    /// ([`Registry::stream_waits`]): those the ground pool made after its last movement update,
    /// the rest of a batch past its budget, those its pacing or full outbox held back then. They
    /// go without waiting for it to move again, and the pool, which drops a column no longer asked
    /// for (`libretrv_world::ground_pool`), sees them still asked for. Streaming still starts with
    /// a player's first movement update. A player out of turn waits for a later think: it has not
    /// moved since its last call, so nothing is to be forgotten.
    pub(super) fn stream_waiting(&mut self) {
        let now = Instant::now();
        let mut waiting: Vec<SessionId> = (self.members.keys().copied())
            .filter(|&session| matches!(self.stream_turn(session, now), Some(Turn::Open(_))))
            .filter(|&session| self.registry.stream_waits(session))
            .collect();
        waiting.sort_unstable();
        for session in waiting {
            self.send_streamed(session);
        }
    }

    /// The cells the players of `world` should see at `positions`, as the world shows them
    /// ([`libretrv_world::Instance::cell_at`]), in the variant in force; a block without a material is
    /// left out.
    fn cells_at(&self, world: WorldId, positions: &[[i32; 3]]) -> Vec<([i32; 3], Cell)> {
        let Some(instance) = self.registry.instance(world) else {
            return Vec::new();
        };
        let open = !self.protection(world);
        let mut cells: Vec<([i32; 3], Cell)> = positions
            .iter()
            .filter_map(|&pos| {
                let cell = instance.cell_at(build::block_pos(pos), open);
                if cell.is_none() {
                    trace!("a block without a material has no map cell; not shown");
                }
                cell.map(|cell| (pos, cell))
            })
            .collect();
        // A delve's dug cells take their light from their neighbours (gap-2-12 §3).
        if instance.delve().is_some() {
            libretrv_world::delves::ground::cells::light_dug(instance, &mut cells);
        }
        cells
    }

    /// The block changes that show `positions` of `world` to the player of `to` as the world holds
    /// them ([`WorldHost::cells_at`]), then the stage of each garden plant among them not at 0
    /// ([`protocol::plant_stage`]; OBSERVED: the 455 stage messages after arriving gardens' block
    /// changes in the client's loaded columns, none for the 52 at 0), joined in frames
    /// ([`Lane::send`]).
    pub(super) fn cell_changes(
        &self,
        world: WorldId,
        positions: &[[i32; 3]],
        to: SessionId,
    ) -> Vec<RawMessage> {
        let instance = self.registry.instance(world);
        let bodies = positions.iter().filter_map(|&pos| {
            let body = instance?.body_at(build::block_pos(pos))?;
            Some((pos, body))
        });
        let mut changes = build::block_changes_with(self.cells_at(world, positions), bodies);
        let state = |&pos: &[i32; 3]| {
            let (instance, pos) = (instance?, build::block_pos(pos));
            let held = instance.has_column(to, pos);
            instance.plant_state(pos).filter(|_| held)
        };
        let stages = positions.iter().filter_map(|pos| Some((*pos, state(pos)?)));
        let stages = stages.filter(|&(_, state)| state != 0);
        changes.extend(stages.map(|(pos, state)| protocol::plant_stage(pos, state)));
        changes
    }

    /// The changes that show the player of `to` the garden plants `plants` of `world` in the form
    /// `form` names, with the stage of each that names one.
    pub(super) fn plant_changes(
        &self,
        world: WorldId,
        plants: &[(BlockPos, Option<u32>)],
        form: PlantForm,
        to: SessionId,
    ) -> Vec<RawMessage> {
        let Some(instance) = self.registry.instance(world) else {
            return Vec::new();
        };
        let changes = |plants: &[(BlockPos, Option<u32>)]| {
            let body = |&(pos, _): &(BlockPos, _)| Some((pos.to_array(), instance.body_at(pos)?));
            let positions: Vec<[i32; 3]> = match form {
                PlantForm::Bodies => Vec::new(),
                PlantForm::Harvest | PlantForm::Water => {
                    plants.iter().map(|(pos, _)| pos.to_array()).collect()
                }
            };
            let cells = self.cells_at(world, &positions);
            build::block_changes_with(cells, plants.iter().filter_map(body))
        };
        let stage = |&(pos, state): &(BlockPos, Option<u32>)| {
            let state = state.filter(|_| instance.has_column(to, pos))?;
            Some(protocol::plant_stage(pos.to_array(), state))
        };
        if form != PlantForm::Water {
            let mut shown = changes(plants);
            shown.extend(plants.iter().filter_map(stage));
            return shown;
        }
        let mut chunks: BTreeMap<[i32; 3], Vec<(BlockPos, Option<u32>)>> = BTreeMap::new();
        for &plant in plants {
            let (corner, _) = build::chunk_cell(plant.0.to_array());
            chunks.entry(corner).or_default().push(plant);
        }
        let chunk = |plants: &Vec<_>| {
            let stages = plants.iter().filter_map(stage);
            stages.chain(changes(plants)).collect::<Vec<_>>()
        };
        chunks.values().flat_map(chunk).collect()
    }

    /// Sends the players of `sessions` the block changes that show `positions` of `world` as the
    /// world holds them ([`WorldHost::cell_changes`]), on their map-data connections, as messages
    /// they must not miss.
    pub(super) fn show_cells(
        &mut self,
        sessions: &[SessionId],
        world: WorldId,
        positions: &[[i32; 3]],
    ) {
        for &session in sessions {
            let changes = self.cell_changes(world, positions, session);
            if !changes.is_empty() {
                self.send_map(session, changes, Delivery::Reliable);
            }
        }
    }
}

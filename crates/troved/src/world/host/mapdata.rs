//! The world host's map data: the entry's map data, the map columns it streams and sends again
//! after a protection switch, and the cells it shows the players.
//!
//! # Map streaming
//!
//! With [`MapStream`] given at [`WorldHost::start`], the hub's terrain is the entry's map columns
//! and a flat column beyond them, as trove-world's model holds them ([`crate::world::columns`]).
//! Every column the host sends is the hub's instance's ([`trove_world::Instance::column`]): the
//! model's column with the world's edits inside it baked in. trove-world decides which columns go
//! to whom (docs/refactor.md step 5.3, [`trove_world::stream`]): it keeps, for each client in the
//! hub, the columns it holds, the entry's from its entry on. With the streaming settings too, the
//! hub's bounds are [`columns::HUB_STREAM_BOUNDS`], and after every movement tick (the real client
//! ticks at about 5 Hz, moving or not, so the first comes right after the entry) the host asks
//! trove-world what is due ([`Registry::columns_due`]): the columns within the streaming circle of
//! the player's column that it does not hold, nearest first, at most
//! [`columns::COLUMNS_PER_FRAME`] per tick, each `WORLD_MAP_DATA` in a frame of its own on the
//! player's map-data outbox (as the entry's columns go) unless it is past half ([`Lane`]), as
//! messages it must not miss, and the
//! placed objects in them after them on its world outbox. The host keeps the flow control: while
//! the map-data outbox holds more than [`MAP_STREAM_LOW_WATER_BYTES`] or has fewer than
//! [`MAP_STREAM_LOW_WATER_FRAMES`] frames free it gives trove-world no budget, so a tick sends no
//! column and streaming never fills the outbox. A column that leaves the circle is forgotten, with
//! nothing sent, and goes again when it comes back (the entry's own columns as the model has them,
//! their owner included, and the edits inside them), as the official server sent its columns
//! (OBSERVED, docs/research/protocol-map/world.md section 2.4).
//!
//! # The protection switch
//!
//! Each world has a protection switch (the store's `worlds.protection`, on by default;
//! [`WorldHost::set_protection`], `trovectl world protection`, `!protection`), which trove-world
//! stores and keeps in force in the world's row ([`Registry::set_protection`]). For the hub with
//! columns of its own it picks the variant of every column troved sends: protected, as captured
//! with its owner, or open, which the client lets every player mine. The map-data connection asks
//! the host for the entry's map data ([`WorldHost::entry_map_data`]), which encodes the entry's
//! columns in the variant in force, and trove-world records which for the player's join
//! ([`Registry::entry_columns`]); streaming and the cells a refused edit puts back follow the
//! switch too. When the switch changes, trove-world queues every column each player of the hub
//! holds to go to it again, nearest first, and the host sends them as trove-world names them
//! ([`Registry::resend_due`]): at once, then with each movement tick, before streaming, at most
//! [`columns::COLUMNS_PER_FRAME`] at a time and under the same low-water marks, each with the
//! edits inside it and followed by the placed objects in it. A player whose entry went out in the
//! other variant (the switch came while it entered) gets its columns again from its join on. In
//! other worlds the switch is only stored.
//!
//! # A column the client lacks
//!
//! The client asks for a column within its view that it does not hold while it holds the four
//! beside it, 2.5 s after it saw the gap and again while the gap lasts (`WORLD_COLUMN_REQUEST`
//! on the world connection, FACT, docs/research/protocol-map/world.md section 2.4); it asked about
//! every 4 s in the owner's sessions of 2026-10-21 to 2026-10-23, and troved used to ignore it. A
//! column trove-world says the player holds goes to it again, ahead of a protection switch's
//! re-send, the way those go ([`WorldHost::column_requested`]); one it does not hold is
//! streaming's.

use std::collections::BTreeMap;
use std::time::Instant;

use tracing::{debug, info, trace, warn};
use trove_codec::RawMessage;
use trove_content::kiwi::Cell;
use trove_store::{Actor, Store, WorldId, WorldKind};
use trove_world::{BlockPos, EntityId, Outgoing, SessionId, WorldError, WorldEvent};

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
    /// The hub's terrain as trove-world's model of its columns: the entry's, the captured ones
    /// past them and the flat one beyond.
    pub(crate) terrain: trove_world::ColumnTerrain,
    /// The columns' block-entity updates, which the model does not hold and every message of
    /// their column carries ([`columns::block_entity_overrides`]).
    pub(crate) block_entities: columns::BlockEntities,
    /// The radius; `None` streams nothing past the entry's columns.
    pub(crate) settings: Option<MapStreamSettings>,
}

/// The forms trove-world's garden plant events go out in ([`WorldHost::plant_changes`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PlantForm {
    /// A sweep's rolls and withers (`PlantsChanged`): the bodies alone, then the stages (ours,
    /// the gardening design's U3).
    Bodies,
    /// A harvest (`PlantsHarvested`): the cells with their bodies, then the stages (the cell
    /// ours, U3).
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

/// The `WORLD_MAP_DATA` of the column at `origin` as `instance` sends it now, in the variant
/// `open` names, the world's edits inside it baked in (module docs), with the column's
/// block-entity updates of `block_entities`. `None`, and a warning, when it does not encode (never
/// at startup, `columns::warm`) or the world has no columns.
pub(super) fn column_message(
    instance: &trove_world::Instance,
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
    /// Whether the official protection of `world` holds: the switch trove-world holds in force for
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
    /// first (audited as `world.protection` with `note`), then in force. For the hub, its columns
    /// go out in the variant the switch names from now on (module docs): the entry's map data of a
    /// player who enters later, the columns streamed, the cells a refused edit puts back. Every
    /// player of the hub that trove-world queued ([`trove_world::ProtectionSwitch::resend`]) gets
    /// every column it holds again, the first ones at once and the others with its movement ticks
    /// ([`Registry::resend_due`]), each with the edits inside it and followed by the placed objects
    /// in it. Elsewhere only the switch changes: troved's generated terrain carries no protection.
    /// Returns whether it changed.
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
    /// sends it before the player joins (`crate::world::mapdata`, module docs): `messages`, the
    /// entry's map data, with each of the entry's own columns as the hub's model encodes it in the
    /// variant the world's protection switch holds in force now, without the world's edits, which
    /// follow at the join ([`columns::entry_map_data`]). trove-world records the variant for the
    /// player's join ([`Registry::entry_columns`]), which sends the columns again when a switch
    /// came in between. `messages` as they are in a world whose columns trove-world does not keep
    /// views of.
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

    /// The map-data connection of `entity`'s player in `world` sent the entry's map data in the
    /// variant `open` names without the host ([`WorldHost::entry_map_data`]): it gave up waiting
    /// for the store thread and sent the entry as captured, the protected variant
    /// (`crate::world::mapdata`). trove-world records it for the player's join
    /// ([`Registry::entry_columns_sent`]); a player that joined already gets its columns again
    /// when that is not the variant in force.
    pub(crate) fn entry_map_data_sent(&mut self, world: WorldId, entity: EntityId, open: bool) {
        if let Some(session) = self.registry.entry_columns_sent(world, entity, open) {
            debug!(
                session = %session,
                "the player's entry went out in the variant not in force; its columns go again"
            );
            self.send_resent(session);
        }
    }

    /// How many map columns the player of `session` may be sent now, the host's flow control
    /// (module docs): [`columns::COLUMNS_PER_FRAME`] while its map-data outbox is below the
    /// streaming low-water marks, none while it is above them or without a map-data connection.
    fn map_budget(&self, session: SessionId) -> usize {
        let room = self
            .members
            .get(&session)
            .and_then(|member| member.map.as_ref())
            .is_some_and(|map| map.below(MAP_STREAM_LOW_WATER_FRAMES, MAP_STREAM_LOW_WATER_BYTES));
        if room { columns::COLUMNS_PER_FRAME } else { 0 }
    }

    /// Sends the player of `session` the next columns trove-world queued for it after a
    /// protection switch ([`Registry::resend_due`]), in the variant in force, as many as its
    /// map-data outbox has room for ([`WorldHost::map_budget`]), each with the edits inside it and
    /// followed by the placed objects in it, as a streamed column is.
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

    /// Routes `events`, columns trove-world has due and what stands in them: the columns first, as
    /// they go, then the plots and placed objects in them joined ([`WorldHost::route_joined`]),
    /// so that a full garden's upkeep entities take few of the player's world frames.
    fn route_columns(&mut self, events: Vec<Outgoing>) {
        let (columns, shown): (Vec<Outgoing>, Vec<Outgoing>) = (events.into_iter())
            .partition(|outgoing| matches!(outgoing.event, WorldEvent::ColumnsDue { .. }));
        self.route(columns, None);
        self.route_joined(shown);
    }

    /// The client of `session`'s player lacks the map column at `origin` (`WORLD_COLUMN_REQUEST`,
    /// module docs): a column trove-world says it holds goes to it again ahead of the rest of its
    /// re-send queue ([`Registry::column_requested`]), at once when its map-data outbox has room,
    /// else with its next movement tick. Any other is left to streaming.
    pub(crate) fn column_requested(&mut self, session: SessionId, origin: [i32; 2]) {
        if self.registry.column_requested(session, origin) {
            debug!(session = %session, "the client lacks a map column it was sent; it goes again");
            self.send_resent(session);
        } else {
            trace!(session = %session, "the client asked for a map column it does not hold; ignored");
        }
    }

    /// Sends the player of `session` what map streaming has due for it now
    /// ([`Registry::columns_due`]), paced as the official server paced its columns
    /// ([`columns::StreamPacing`]): nothing for a while after the player joined, then a batch at
    /// most once a period, and only while its map-data outbox has room
    /// ([`WorldHost::map_budget`]): the columns, each with the edits made in it and followed by
    /// the placed objects in it; the far ones it forgot need nothing sent. The pacing is the
    /// official one since the real client crashed in a render worker 2 s after entering an
    /// adventure world, where troved streamed up to 80 columns a second from the first movement
    /// tick (docs/flows.md section 3, step 5).
    pub(super) fn send_streamed(&mut self, session: SessionId) {
        let pacing = self.stream_pacing;
        let now = Instant::now();
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let held = now.saturating_duration_since(member.joined) < pacing.hold;
        let early = member
            .streamed_at
            .is_some_and(|at| now.saturating_duration_since(at) < pacing.period);
        if held || early {
            return;
        }
        if self.map_budget(session) == 0 {
            if let Some(member) = self.members.get_mut(&session) {
                member.held_back += u64::from(member.map.is_some());
            }
            return;
        }
        let events = self.registry.columns_due(session, pacing.batch);
        if let Some((columns, _)) = columns_in(&events) {
            trace!(session = %session, columns, "map columns streamed");
            if let Some(member) = self.members.get_mut(&session) {
                member.streamed_at = Some(now);
                member.streamed += columns as u64;
            }
        }
        self.route_columns(events);
    }

    /// The cells the players of `world` should see at `positions`, as the world shows them
    /// ([`trove_world::Instance::cell_at`]): the map columns' own cell, in the variant the world's
    /// protection switch puts in force, where the terrain was never edited (the hub with its
    /// columns), else the block's cell. The columns the host sends hold the same cells. A block
    /// without a material is left out.
    fn cells_at(&self, world: WorldId, positions: &[[i32; 3]]) -> Vec<([i32; 3], Cell)> {
        let Some(instance) = self.registry.instance(world) else {
            return Vec::new();
        };
        let open = !self.protection(world);
        positions
            .iter()
            .filter_map(|&pos| {
                let cell = instance.cell_at(build::block_pos(pos), open);
                if cell.is_none() {
                    trace!("a block without a material has no map cell; not shown");
                }
                cell.map(|cell| (pos, cell))
            })
            .collect()
    }

    /// The block changes that show `positions` of `world` to the player of `to` as the world holds
    /// them ([`WorldHost::cells_at`]), with their cells' block entities
    /// ([`trove_world::Instance::body_at`]: a planted cell's), one per chunk, then the stage of
    /// each garden plant among them whose state is not 0 in a column it holds
    /// ([`protocol::plant_stage`]; OBSERVED: the 455 stage messages after arriving gardens' block
    /// changes in the client's loaded columns, none for the 52 at 0); a player's lane joins them
    /// in frames of up to [`build::MAP_FRAME_BYTES`] ([`Lane::send`]), as the official server
    /// batched its map data, so that a stamp's hundreds of chunks take few of the outbox's frames.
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
    /// `form` names: their bodies in list 4, alone or with their cells ([`WorldHost::cells_at`]),
    /// one change per chunk, and the stage of each that names one in a column it holds (the
    /// gardening design's section 11).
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

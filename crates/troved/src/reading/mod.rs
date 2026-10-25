//! How troved's own clients read the messages troved sends: the puppets (the `world::puppets`
//! module) and the tests, troved's and trove-tools'. Each reader takes what a builder of
//! [`crate::protocol`] makes, a message or a part of one, and gives what a client sees in it, so
//! this module is the counterpart of [`crate::protocol`], which builds the messages and holds
//! every wire choice troved makes. Outside the tests only the puppets read with it.
//!
//! The readers go through the shared code: a message through trove-codec, typed by the schema
//! set `exe-103-457` wherever a reader decodes it whole, and the entities and component runs
//! inside it through trove-entity's reader, against the component schema: an entity's bodies
//! whole, an update's and a form-A spawn's as deltas (FACT, docs/research/protocol-map/encoding.md
//! section 3.1). Each takes the fields it reports wherever their body holds them, and reads only
//! the components it reports: a body the grammar cannot read fails only itself
//! (`UpdateView::parse_lenient`, `EntityView::parse_lenient`).
//!
//! The readers come in the order of the builders' connection phases: the AS, the world login,
//! the map-data connection, entities and their updates, and the store.

use trove_codec::generated::exe_103_457 as wire;
use trove_codec::{Message, RawMessage};
use trove_entity::{Change, ComponentView, EntityView, UpdateView, Val, wires};

use crate::protocol::{CellOverride, INFO_CHANNEL, PLAYER_LINE_KIND, SYSTEM_LINE_KIND};

// ===== The AS ====================================================================================

/// Reads a [`system_line`](crate::protocol::system_line) (for test clients): its text; `None` for
/// any other message.
#[must_use]
pub fn parse_system_line(message: &RawMessage) -> Option<String> {
    let nm = wire::NetNm::from_raw(message).ok()?;
    let wire::NetNmInner::ChatMessage(line) = nm.inner().ok()? else {
        return None;
    };
    (line.line_kind == Some(SYSTEM_LINE_KIND) && line.channel == INFO_CHANNEL)
        .then(|| line.text.expose().clone())
}

/// A player's chat line as [`player_line`](crate::protocol::player_line) writes it, read back by
/// test clients.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerLine {
    /// Field 1, the sender's name.
    pub sender: String,
    /// Field 7.
    pub text: String,
    /// Field 9, the channel's name.
    pub channel: String,
}

/// Reads a [`player_line`](crate::protocol::player_line); `None` for any other message.
#[must_use]
pub fn parse_player_line(message: &RawMessage) -> Option<PlayerLine> {
    let nm = wire::NetNm::from_raw(message).ok()?;
    let wire::NetNmInner::ChatMessage(line) = nm.inner().ok()? else {
        return None;
    };
    (line.line_kind == Some(PLAYER_LINE_KIND)).then(|| PlayerLine {
        sender: line
            .sender_name
            .as_ref()
            .map(|name| name.expose().clone())
            .unwrap_or_default(),
        text: line.text.expose().clone(),
        channel: line.channel.clone(),
    })
}

/// A world assignment as [`login_notices`](crate::protocol::login_notices) writes it, read back by
/// test clients.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorldAssignment {
    /// The address part of `<address>:<port>`, an IPv6 literal without its brackets.
    pub address: String,
    /// The world port.
    pub port: u16,
    /// The world id, which the client sends back in `WORLD_CHANNEL_JOIN`.
    pub world_id: i64,
    /// `NM_WORLD_INFO` field 4.
    pub kind: Option<u32>,
}

/// Reads a `NET_NM` carrying `NM_WORLD_INFO`; `None` for any other message.
#[must_use]
pub fn parse_world_assignment(message: &RawMessage) -> Option<WorldAssignment> {
    let nm = wire::NetNm::from_raw(message).ok()?;
    let wire::NetNmInner::NmWorldInfo(info) = nm.inner().ok()? else {
        return None;
    };
    let (address, port) = info.address.rsplit_once(':')?;
    let address = match address.strip_prefix('[') {
        Some(bracketed) => bracketed.strip_suffix(']')?,
        None => address,
    };
    Some(WorldAssignment {
        address: address.to_owned(),
        port: port.parse().ok()?,
        world_id: info.world_id?,
        kind: info.world_kind,
    })
}

// ===== The world login ===========================================================================

/// The entity a `WORLD_LOCAL_PLAYER_LOADED` names, for test clients and tools (troved's tests,
/// trovecap's): field 0, a non-zero wire-3 varint, the only form P1 accepts (section 3.2). The
/// hub entry sends the message with the player's own entity in field 2, as the official server
/// did (about 500 KB, the player's profile; s1-gameplay-messages section 12).
#[must_use]
pub fn parse_local_player_loaded(message: &RawMessage) -> Option<u64> {
    wire::WorldLocalPlayerLoaded::from_raw(message)
        .ok()
        .map(|loaded| loaded.entity_id)
}

// ===== The map-data connection ===================================================================

/// Reads [`override_lists`](crate::protocol::override_lists) back (for test clients); `None` when
/// the lists do not line up or a value does not fit.
#[must_use]
pub fn parse_override_lists(overrides: &wire::MapdataChunkOverrides) -> Option<Vec<CellOverride>> {
    let empty = Vec::new();
    let cells = overrides.cells.as_ref().unwrap_or(&empty);
    let parts = [&overrides.kinds, &overrides.data_high, &overrides.light]
        .map(|list| list.as_ref().unwrap_or(&empty));
    if parts.iter().any(|part| part.len() != cells.len()) {
        return None;
    }
    cells
        .iter()
        .enumerate()
        .map(|(i, &cell)| {
            Some(CellOverride {
                cell: u16::try_from(cell).ok()?,
                kind: u16::try_from(parts[0][i]).ok()?,
                data: parts[1][i],
                light: u16::try_from(parts[2][i]).ok()?,
            })
        })
        .collect()
}

/// Reads a [`block_change`](crate::protocol::block_change) (for test clients): the chunk's corner
/// and its cells.
#[must_use]
pub fn parse_block_change(message: &RawMessage) -> Option<([i32; 3], Vec<CellOverride>)> {
    let change = wire::MapdataBlockChange::from_raw(message).ok()?;
    let corner = [change.chunk_x, change.chunk_y, change.chunk_z].map(|v| v.unwrap_or(0));
    Some((corner, parse_override_lists(&change.overrides)?))
}

// ===== Entities and their updates ================================================================

/// The entity a `WORLD_ENTITY_UPDATE` names (field 0) and its component run (field 1), each body
/// read as a delta on its own; `None` for any other message and for a run that does not frame.
fn read_entity_update(message: &RawMessage) -> Option<(u64, UpdateView<'_>)> {
    if message.type_id != wire::WorldEntityUpdate::TYPE_ID {
        return None;
    }
    let entity = message
        .field(0)
        .and_then(|field| field.value.as_int())
        .and_then(|value| u64::try_from(value).ok())?;
    let run = message.field(1)?.value.as_bytes()?;
    Some((entity, UpdateView::parse_lenient(run).ok()?))
}

/// The first component of `update` when it is component `wire`.
fn leading<'v, 'a>(update: &'v UpdateView<'a>, wire: u64) -> Option<&'v ComponentView<'a>> {
    update.components().first().filter(|c| c.wire() == wire)
}

/// Field `num` of a transform (0x2E), f0 the position or f1 the velocity, when it holds the three
/// floats of a `vector3`.
fn transform_vec3(transform: &ComponentView<'_>, num: u64) -> Option<[f32; 3]> {
    match transform.get(0, num)? {
        Val::Floats(values) => values.try_into().ok(),
        _ => None,
    }
}

/// The yaw of a transform's rotation (f6, a quaternion), `2·atan2(qy, qw)`, the inverse of
/// [`yaw_quaternion`](crate::protocol::yaw_quaternion).
fn transform_yaw(transform: &ComponentView<'_>) -> Option<f32> {
    match transform.get(0, 6)? {
        Val::Floats(q) => match q[..] {
            [_, qy, _, qw] => Some(2.0 * qy.atan2(qw)),
            _ => None,
        },
        _ => None,
    }
}

/// An `int` or `enum` field's value: 0x14 f2, 0xA2 f1 and f2, a vector element of 0x84 f2.
fn int_of(value: Val) -> Option<i64> {
    match value {
        Val::Int(value) => Some(value),
        _ => None,
    }
}

/// The yaw of the facing of the transform that leads `run`, a component run such as a
/// [`transform_component`](crate::protocol::transform_component) or `WORLD_ENTITY_UPDATE` field 1:
/// `2·atan2(qy, qw)` of field 6 (for test clients); `None` when it carries none or the run does not
/// lead with a transform that reads. Kept for the facing tests of `world::host` and
/// `tests/actions.rs`: step 2.2 of docs/refactor.md drops it, which waits for a commit that may
/// touch host.rs.
#[must_use]
pub fn parse_transform_yaw(run: &[u8]) -> Option<f32> {
    let update = UpdateView::parse_lenient(run).ok()?;
    transform_yaw(leading(&update, wires::TRANSFORM)?)
}

/// Reads a [`transform_update`](crate::protocol::transform_update) (for test clients): the entity,
/// its position and its velocity, fields 0 and 1 of the transform that leads the update; `None` for
/// an update that does not lead with a transform holding a position.
#[must_use]
pub fn parse_transform_update(message: &RawMessage) -> Option<(u64, [f32; 3], Option<[f32; 3]>)> {
    let (entity, update) = read_entity_update(message)?;
    let transform = leading(&update, wires::TRANSFORM)?;
    let position = transform_vec3(transform, 0)?;
    Some((entity, position, transform_vec3(transform, 1)))
}

/// Reads an [`input_update`](crate::protocol::input_update): the entity, its movement keys and the
/// locomotion state; `None` for an update without both components.
#[must_use]
pub fn parse_input_update(message: &RawMessage) -> Option<(u64, i64, i64)> {
    let (entity, update) = read_entity_update(message)?;
    let Val::Int(keys) = update.component(wires::INPUT)?.get(0, 0)? else {
        return None;
    };
    let Val::Int(state) = update.component(wires::LOCOMOTION)?.get(0, 0)? else {
        return None;
    };
    Some((entity, keys, state))
}

/// Most bytes [`read_zlib_unfinished`] inflates: 16 MiB, far above any player entity (the
/// official others' entities are under 200 KB, the own entity about 500 KB).
pub const MAX_PLAYER_ENTITY: usize = 16 << 20;

/// Reads back a zlib stream that may be unfinished, as
/// [`zlib_unfinished`](crate::protocol::zlib_unfinished) writes it (for test clients); `None` for a
/// broken stream, input left over, or more than [`MAX_PLAYER_ENTITY`] bytes.
#[must_use]
pub fn read_zlib_unfinished(stream: &[u8]) -> Option<Vec<u8>> {
    use flate2::{Decompress, FlushDecompress, Status};
    if stream.len() < 2 {
        // Not even a zlib header.
        return None;
    }
    let mut inflater = Decompress::new(true);
    let mut out = Vec::with_capacity(stream.len().saturating_mul(4).min(MAX_PLAYER_ENTITY));
    loop {
        if out.len() == out.capacity() {
            let room = MAX_PLAYER_ENTITY
                .checked_sub(out.len())
                .filter(|room| *room > 0)?;
            out.reserve_exact(room.min(out.len().max(64 * 1024)));
        }
        let taken = usize::try_from(inflater.total_in()).ok()?;
        let before = (inflater.total_in(), inflater.total_out());
        let status = inflater
            .decompress_vec(stream.get(taken..)?, &mut out, FlushDecompress::Sync)
            .ok()?;
        if status == Status::StreamEnd {
            return Some(out);
        }
        if (inflater.total_in(), inflater.total_out()) == before {
            let read = usize::try_from(inflater.total_in()).ok()?;
            return (read == stream.len()).then_some(out);
        }
    }
}

/// Another player as a [`player_full_data_of`](crate::protocol::player_full_data_of) message shows
/// it. Its name is left out, so that what a test client reports never carries one; tests read it
/// from the entity themselves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShownPlayer {
    /// Its entity id.
    pub entity: u64,
    /// Where it stands, when the entity holds a transform.
    pub position: Option<[f32; 3]>,
    /// Its facing, `2·atan2(qy, qw)` of the transform's field 6, when the entity holds one.
    pub yaw: Option<f32>,
    /// Its class's wire number, when the entity carries one.
    pub class: Option<i64>,
}

/// Reads a [`player_full_data_of`](crate::protocol::player_full_data_of) message (for test
/// clients): the entity is read through trove-entity, its bodies whole
/// ([`EntityView::parse_lenient`]), so a built player's others' entity reads, and so does a smaller
/// one. The position and facing are fields 0 and 6 of the transform, the class field 2 of 0x14;
/// each is `None` when the entity lacks it or its body does not read, and all are when the stream
/// or the entity's framing does not.
#[must_use]
pub fn parse_player_full_data(message: &RawMessage) -> Option<ShownPlayer> {
    if message.type_id != wire::WorldPlayerFullData::TYPE_ID {
        return None;
    }
    let entity = message
        .field(0)
        .and_then(|field| field.value.as_int())
        .and_then(|value| u64::try_from(value).ok())?;
    let mut shown = ShownPlayer {
        entity,
        position: None,
        yaw: None,
        class: None,
    };
    let Some(blob) = message
        .field(1)
        .and_then(|field| field.value.as_bytes())
        .and_then(|stream| read_zlib_unfinished(stream))
    else {
        return Some(shown);
    };
    let Ok(view) = EntityView::parse_lenient(&blob) else {
        return Some(shown);
    };
    if let Some(transform) = view.component(wires::TRANSFORM) {
        shown.position = transform_vec3(transform, 0);
        shown.yaw = transform_yaw(transform);
    }
    shown.class = view
        .component(wires::CLASS)
        .and_then(|class| int_of(class.get(0, 2)?));
    Some(shown)
}

/// Reads an update of another player's class (for test clients): the entity and its class, field
/// 2 of the class component among the update's components (a class switch's update carries the
/// ability bar before it, `crate::world::host::class_switch_update`). OBSERVED: the official
/// server tells the others of a switch only through an update of the player's entity whose
/// component 0x14 sets the active class (s1-gameplay-messages sections 4.3 and 12.3). Field 2
/// reads in the official form, `20 <zigzag>`, and in the one troved wrote before it followed the
/// official form, `22 <zigzag>`.
#[must_use]
pub fn parse_class_update(message: &RawMessage) -> Option<(u64, i64)> {
    let (entity, update) = read_entity_update(message)?;
    let class = int_of(update.component(wires::CLASS)?.get(0, 2)?)?;
    Some((entity, class))
}

/// Reads a [`player_removed`](crate::protocol::player_removed) message (for test clients).
#[must_use]
pub fn parse_player_removed(message: &RawMessage) -> Option<u64> {
    if message.type_id != wire::WorldPlayerRemoved::TYPE_ID {
        return None;
    }
    wire::WorldPlayerRemoved::from_raw(message).ok()?.entity_id
}

/// A mob as an [`object_spawn`](crate::protocol::object_spawn) message shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct ShownObject {
    /// Its entity id.
    pub entity: u64,
    /// `WORLD_SPAWN_ENTITY` field 2.
    pub asset_path: Option<String>,
    /// The cell origin of fields 3 to 5, an absent field as 0.
    pub cell: [i32; 3],
    /// Where it stands: field 0 of the override list's transform, if it has one that reads.
    pub position: Option<[f32; 3]>,
    /// The yaw of the transform's facing, `2·atan2(qy, qw)`, when it carries one (a placed
    /// object's turn, [`placed_object_spawn`](crate::protocol::placed_object_spawn)).
    pub yaw: Option<f32>,
    /// The override list's length.
    pub overrides: usize,
}

/// Reads an [`object_spawn`](crate::protocol::object_spawn) message (for test clients): the typed
/// `WORLD_SPAWN_ENTITY`, and its override list read as deltas through trove-entity
/// ([`UpdateView::parse_lenient`]); the position and yaw are `None` when the list does not frame or
/// its transform does not read.
#[must_use]
pub fn parse_object_spawn(message: &RawMessage) -> Option<ShownObject> {
    if message.type_id != wire::WorldSpawnEntity::TYPE_ID {
        return None;
    }
    let spawn = wire::WorldSpawnEntity::from_raw(message).ok()?;
    let overrides = UpdateView::parse_lenient(&spawn.entity).ok();
    let transform = overrides
        .as_ref()
        .and_then(|overrides| overrides.component(wires::TRANSFORM));
    Some(ShownObject {
        entity: spawn.entity_id?,
        asset_path: spawn.asset_path,
        cell: [spawn.cell_x, spawn.cell_y, spawn.cell_z].map(|value| value.unwrap_or(0)),
        position: transform.and_then(|transform| transform_vec3(transform, 0)),
        yaw: transform.and_then(transform_yaw),
        overrides: spawn.entity.len(),
    })
}

/// Reads an [`object_activation`](crate::protocol::object_activation) message (for test clients):
/// the entity and the activation's length; `None` for an update whose field 1 does not frame as
/// exactly the components 0x58, 0x26, 0x0E and 0x76, in that order. Only the kinds count: a body
/// need not read.
#[must_use]
pub fn parse_object_activation(message: &RawMessage) -> Option<(u64, usize)> {
    const ACTIVATION: [u64; 4] = [
        wires::LOCOMOTION,
        wires::GROUND,
        wires::STATS,
        wires::BEHAVIOUR,
    ];
    let (entity, update) = read_entity_update(message)?;
    let length = message.field(1)?.value.as_bytes()?.len();
    update.wires().eq(ACTIVATION).then_some((entity, length))
}

/// Reads an [`object_despawn`](crate::protocol::object_despawn) message (for test clients): its
/// entity.
#[must_use]
pub fn parse_object_despawn(message: &RawMessage) -> Option<u64> {
    if message.type_id != wire::WorldEntityPosition::TYPE_ID {
        return None;
    }
    wire::WorldEntityPosition::from_raw(message).ok()?.entity_id
}

/// What a test client reads of a [`conveyance_update`](crate::protocol::conveyance_update) or
/// [`hide_mask_update`](crate::protocol::hide_mask_update).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActionUpdate {
    /// The entity updated.
    pub entity: u64,
    /// The conveyance component's kind and slot, when the update carries it.
    pub conveyance: Option<(i64, Option<i64>)>,
    /// The equipment component's hide mask, when the update carries it.
    pub hide_mask: Option<i64>,
}

/// Reads a [`conveyance_update`](crate::protocol::conveyance_update) or
/// [`hide_mask_update`](crate::protocol::hide_mask_update) (for test clients): the conveyance's
/// kind (0xA2 f2) and slot (f1, when given), and the hide mask, element 0 of the vector delta of
/// 0x84 f2. `None` for any other message, for an update holding any other component, and for a
/// conveyance without its kind or an equipment delta that does not set element 0 of f2.
#[must_use]
pub fn parse_action_update(message: &RawMessage) -> Option<ActionUpdate> {
    let (entity, update) = read_entity_update(message)?;
    let mut shown = ActionUpdate {
        entity,
        conveyance: None,
        hide_mask: None,
    };
    for component in update.components() {
        match component.wire() {
            wires::CONVEYANCE => {
                let kind = int_of(component.get(0, 2)?)?;
                let slot = match component.get(0, 1) {
                    Some(slot) => Some(int_of(slot)?),
                    None => None,
                };
                shown.conveyance = Some((kind, slot));
            }
            wires::EQUIPMENT => {
                let entries = component.patch(0, 2)?.entries;
                let (_, change) = entries.into_iter().find(|(index, _)| *index == 0)?;
                let Change::Update(mask) = change else {
                    return None;
                };
                shown.hide_mask = Some(int_of(mask)?);
            }
            _ => return None,
        }
    }
    (shown.conveyance.is_some() || shown.hide_mask.is_some()).then_some(shown)
}

/// Reads a [`mob_position`](crate::protocol::mob_position) (for puppets and test clients): the
/// entity, its position and its velocity; `None` for an update that does not lead with a transform
/// holding a position, a velocity and a rotation, the moving mob's form.
#[must_use]
pub fn parse_mob_position(message: &RawMessage) -> Option<(u64, [f32; 3], [f32; 3])> {
    let (entity, update) = read_entity_update(message)?;
    let transform = leading(&update, wires::TRANSFORM)?;
    let position = transform_vec3(transform, 0)?;
    let velocity = transform_vec3(transform, 1)?;
    // A moving mob's transform carries its facing too.
    transform_yaw(transform).map(|_| (entity, position, velocity))
}

/// Reads the health of a [`health_update`](crate::protocol::health_update) (for test clients): the
/// entity and the `f64`, field 22 of the health component that leads the update.
#[must_use]
pub fn parse_health_update(message: &RawMessage) -> Option<(u64, f64)> {
    let (entity, update) = read_entity_update(message)?;
    match leading(&update, wires::HEALTH)?.get(0, 22)? {
        Val::F64(health) => Some((entity, health)),
        _ => None,
    }
}

/// Reads whether a respawn is allowed in an update of the respawn gate 0x36
/// ([`respawn_gate_open`](crate::protocol::respawn_gate_open),
/// [`respawn_gate_closed`](crate::protocol::respawn_gate_closed)) that leads it, for test clients:
/// its field 1; `None` for another update, or one that leaves field 1 alone.
#[must_use]
pub fn parse_respawn_gate(message: &RawMessage) -> Option<bool> {
    let (_, update) = read_entity_update(message)?;
    match leading(&update, wires::RESPAWN_GATE)?.get(0, 1)? {
        Val::Bool(allowed) => Some(allowed),
        _ => None,
    }
}

// ===== The store =================================================================================

/// Reads an update of a player's class (for test clients): a built player's own update after a
/// class switch or purchase (`crate::world::host::class_switch_update`), or the others' update of
/// a switch. Gives the entity, the active class (field 2 of the class
/// component, read as [`parse_class_update`] reads it) and the ability
/// bar's body as it came, if the update carries one; `None` for an update with no class component
/// or one whose class component does not hold field 2.
#[must_use]
pub fn parse_own_class_update(message: &RawMessage) -> Option<(u64, i64, Option<Vec<u8>>)> {
    let (entity, update) = read_entity_update(message)?;
    let mut class = None;
    let mut bar = None;
    for component in update.components() {
        match component.wire() {
            wires::CLASS => class = Some(int_of(component.get(0, 2)?)?),
            wires::ABILITY_BAR => bar = Some(component.body().to_vec()),
            _ => {}
        }
    }
    Some((entity, class?, bar))
}

#[cfg(test)]
mod tests;

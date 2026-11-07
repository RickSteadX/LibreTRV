//! The map-data connection: its lifetime and pings, block changes and their override lists,
//! the map columns, their manifest and owner notices, and block damage.

use std::time::Duration;

use bytes::Bytes;
use trove_codec::generated::exe_103_457 as wire;
use trove_codec::{F64Bits, Message, RawField, RawMessage, RawValue, Secret};

/// What troved does with the map-data connection once the map data went out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapDataLifetime {
    /// Close it right after the map data (the message doc's INFERRED reading of P1's
    /// "short-lived").
    CloseAfterMapData,
    /// Keep it open, with [`mapdata_ping`]s, until the player's world connection ends.
    FollowWorldConnection,
}

/// How long the map data waits after the world connection has sent `WORLD_DATA`.
///
/// OBSERVED order: in all three S1 world logins `WORLD_DATA` came first and the first map batch
/// 1.2 to 1.4 s later (s2b-s7a section 4.1). INFERRED delay: a client that reads its world and
/// map-data connections side by side could take two messages sent microseconds apart in either
/// order; a tenth of a second keeps `WORLD_DATA` first without the official server's wait.
pub const MAP_DATA_AFTER_WORLD_DATA: Duration = Duration::from_millis(100);

/// OBSERVED: map data lives exactly as long as its world connection (s1-capture-results
/// section 4.1).
pub const MAP_DATA_LIFETIME: MapDataLifetime = MapDataLifetime::FollowWorldConnection;

/// How long after `WORLD_POST_LOGIN_ACK` the first map-data ping goes out: 6.9 to 7.5 s in S1
/// (OBSERVED, s1-capture-results section 4.2).
pub const MAPDATA_FIRST_PING: Duration = Duration::from_secs(7);

/// The map-data ping cadence: every 0.527 s (OBSERVED).
pub const MAPDATA_PING_PERIOD: Duration = Duration::from_millis(527);

/// `MAPDATA_PING`, the server's ping on the map-data connection, which the client echoes byte for
/// byte: empty the first time, then `{0: f64}` (OBSERVED). The value, 0.056 to 1.026 s in S1 and
/// always exactly an f32, is INFERRED to be the server's measured round trip; troved sends the
/// time its previous ping took to come back, rounded to an f32, and leaves the field out until it
/// has one.
#[must_use]
pub fn mapdata_ping(round_trip: Option<Duration>) -> RawMessage {
    wire::MapdataPing {
        seconds: round_trip.map(|elapsed| F64Bits::from_f64(f64::from(elapsed.as_secs_f32()))),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// One changed cell of a 16³ chunk, as `MAPDATA_CHUNK_OVERRIDES` carries it: the cell's index
/// `y·256 + z·16 + x` inside the chunk (OBSERVED order) and what it holds in the map columns' terms:
/// the block kind (a blueprint voxel type; 0 is air), the 32-bit data word and the light
/// (docs/research/s9-map-columns.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellOverride {
    /// `y·256 + z·16 + x` inside the chunk.
    pub cell: u16,
    /// The block kind; 0 is air.
    pub kind: u16,
    /// The data word, as the map columns hold it.
    pub data: u32,
    /// The light word; its low nibble is sky light.
    pub light: u16,
}

/// The `MAPDATA_CHUNK_OVERRIDES` of `cells`: list 0 the cells, list 1 their kinds, list 2 their
/// whole data words (the schema's name `data_high` is older than this), list 3 their light, list 4
/// empty. FACT for 103-457: the client's override code reads them so
/// (docs/research/protocol-map/world.md section 2.2). No cells give the form most column overrides
/// take, list 4 alone (OBSERVED).
#[must_use]
pub fn override_lists(cells: &[CellOverride]) -> wire::MapdataChunkOverrides {
    let list = |part: fn(&CellOverride) -> u32| -> Option<Vec<u32>> {
        (!cells.is_empty()).then(|| cells.iter().map(part).collect())
    };
    wire::MapdataChunkOverrides {
        cells: list(|c| u32::from(c.cell)),
        kinds: list(|c| u32::from(c.kind)),
        data_high: list(|c| c.data),
        light: list(|c| u32::from(c.light)),
        unknown_4: Some(Vec::new()),
        unknown_fields: Vec::new(),
    }
}

/// An integer field the official encoders write only when it is not 0.
fn unless_zero(value: i32) -> Option<i32> {
    (value != 0).then_some(value)
}

/// `MAPDATA_BLOCK_CHANGE {0, 1, 2: the chunk's minimum corner, 3: its changed cells}` on the
/// map-data connection, 85 to 125 ms after the edit request, to the editor too (OBSERVED,
/// s1-gameplay-messages section 6). `chunk` is in blocks, a multiple of 16 on each axis.
#[must_use]
pub fn block_change(chunk: [i32; 3], cells: &[CellOverride]) -> RawMessage {
    block_change_with(chunk, cells, &[])
}

/// [`block_change`] whose list 4 sets the block entities `bodies` of its cells, each the struct
/// `0x0E356D17 {0: the cell's index, 1: its binfab body}` (FACT, the 103-457 exe's override
/// reader `0x140966cd0`; OBSERVED form, all 891 list-4 entries of the hub capture of
/// 2026-10-21's columns), which the client applies after the cells.
#[must_use]
pub fn block_change_with(
    chunk: [i32; 3],
    cells: &[CellOverride],
    bodies: &[(u16, &[u8])],
) -> RawMessage {
    let [x, y, z] = chunk;
    let mut overrides = override_lists(cells);
    let body = |&(cell, body): &(u16, &[u8])| {
        let entity = wire::Exe0e356d17 {
            unknown_0: Some(i32::from(cell)),
            unknown_1: Some(Secret::new(body.to_vec())),
            unknown_fields: Vec::new(),
        };
        RawValue::Struct(entity.to_raw())
    };
    overrides.unknown_4 = Some(bodies.iter().map(body).collect());
    wire::MapdataBlockChange {
        chunk_x: unless_zero(x),
        chunk_y: unless_zero(y),
        chunk_z: unless_zero(z),
        overrides,
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// `WORLD_MAP_DATA`: the 256-tall column at (`x`, `z`), its zlib `kiwid` base `column`, and, when
/// given, the 16 chunks' overrides bottom first with field 5 set, as every column that carried
/// them did. `entry` writes field 4 = 1, the owner the official hub entry's columns carry: field 4
/// is the column's owner, an entity id, which the client applies when field 5 is set, and field 5
/// alone sets the owner to 0 (FACT, docs/research/protocol-map/mining.md section 2.3). troved's
/// own columns never carry it; tests use it to build entry columns like the captured ones.
#[must_use]
pub fn map_column(
    x: i32,
    z: i32,
    column: Bytes,
    overrides: Option<Vec<wire::MapdataChunkOverrides>>,
    entry: bool,
) -> RawMessage {
    let carries = overrides.is_some();
    wire::WorldMapData {
        x: unless_zero(x),
        z: unless_zero(z),
        column,
        overrides,
        entry_column: entry.then_some(1),
        unknown_5: carries.then_some(true),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// `WORLD_MAP_DATA` field 4, the column's owner (FACT, docs/research/protocol-map/mining.md section
/// 2.3).
const MAP_COLUMN_OWNER: u32 = 4;

/// `WORLD_MAP_DATA` of a map column as trove-world's model encodes it
/// ([`trove_world::EncodedColumn`], docs/refactor.md step 4.4): fields 0 and 1 its origin (each
/// left out when 0), 2 its blob, 4 its owner when it has one and 5 when the client is to apply
/// it. Field 4 is an entity id, wider than the schema's `u32`, so it is written by the value rule
/// in its place before field 5, as a captured column carries it. No field 3: the model holds a
/// captured column's cell overrides in its cells ([`encoded_column_with`] adds the block-entity
/// updates it does not hold). FACT for fields 4 and 5: the client sets the column's owner to
/// field 4 when field 5 is set, to 0 without field 4 (mining.md section 2.3).
#[must_use]
pub fn encoded_column(column: &trove_world::EncodedColumn) -> RawMessage {
    encoded_column_with(column, None)
}

/// [`encoded_column`] with field 3 when `block_entities` names one: a captured column's
/// block-entity updates, one `MAPDATA_CHUNK_OVERRIDES` per chunk in field 3's order, each with
/// its list 4 as captured and lists 0 to 3 left out, since their cells are in the column. The
/// client applies list 4 after the cells, to a cell that holds a block entity (FACT,
/// docs/research/protocol-map/world.md section 2.2); the model does not hold block entities'
/// bodies, so they go as captured.
#[must_use]
pub fn encoded_column_with(
    column: &trove_world::EncodedColumn,
    block_entities: Option<&[wire::MapdataChunkOverrides]>,
) -> RawMessage {
    let mut message = wire::WorldMapData {
        x: unless_zero(column.x),
        z: unless_zero(column.z),
        column: Bytes::from_owner(std::sync::Arc::clone(&column.column)),
        overrides: block_entities.map(<[_]>::to_vec),
        entry_column: None,
        unknown_5: column.apply_owner.then_some(true),
        unknown_fields: Vec::new(),
    }
    .to_raw();
    if let Some(owner) = column.owner {
        let at = message
            .fields
            .iter()
            .position(|field| field.num > MAP_COLUMN_OWNER)
            .unwrap_or(message.fields.len());
        message
            .fields
            .insert(at, RawField::uint(MAP_COLUMN_OWNER, owner));
    }
    message
}

/// `MAPDATA_COLUMN_MANIFEST`: the (x, z) of the columns that follow, in the order they are sent,
/// once per map-data connection before the first `WORLD_MAP_DATA` (OBSERVED).
#[must_use]
pub fn column_manifest(columns: &[(i32, i32)]) -> RawMessage {
    wire::MapdataColumnManifest {
        columns: columns
            .iter()
            .map(|&(x, z)| wire::MapdataColumnRef {
                x: unless_zero(x),
                unknown_1: None,
                z: unless_zero(z),
                unknown_fields: Vec::new(),
            })
            .collect(),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// `WORLD_ZONE_STATE {0: [{0: MAPDATA_COLUMN_REF {0: x, 2: z}, 1: the region's 32 bytes}]}` on
/// the world connection: what the player has seen of its adventure world, the regions given whole
/// (`trove_world::explored`; FACT the client's reading, OBSERVED the form: each corner coordinate
/// left out when 0, the hub's entry holding the message empty).
#[must_use]
pub fn zone_state(regions: &[trove_world::explored::Region]) -> RawMessage {
    wire::WorldZoneState {
        unknown_0: Some(
            regions
                .iter()
                .map(|region| {
                    wire::Exe0a39720b {
                        unknown_0: Some(
                            wire::MapdataColumnRef {
                                x: unless_zero(region.origin[0]),
                                unknown_1: None,
                                z: unless_zero(region.origin[1]),
                                unknown_fields: Vec::new(),
                            }
                            .to_raw(),
                        ),
                        unknown_1: Some(Bytes::copy_from_slice(&region.mask)),
                        unknown_fields: Vec::new(),
                    }
                    .to_raw()
                })
                .collect(),
        ),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// `MAPDATA_COLUMN_NOTICE {0: x, 1: z, 2: owner}`: the column at (`x`, `z`) that the client holds
/// takes `owner`, 0 when it is `None` or 0 (field 2 left out then), as `WORLD_MAP_DATA` fields 4 and
/// 5 set it (FACT, the client's handler, docs/research/protocol-map/world.md section 2.4); it
/// unloads nothing. OBSERVED: the official hub sent it without field 2, for columns 80 to 182
/// blocks from the player. troved sends none yet.
#[must_use]
pub fn column_owner(x: i32, z: i32, owner: Option<u64>) -> RawMessage {
    wire::MapdataColumnNotice {
        x: unless_zero(x),
        z: unless_zero(z),
        unknown_2: owner
            .filter(|&owner| owner != 0)
            .and_then(|owner| i64::try_from(owner).ok()),
        ..wire::MapdataColumnNotice::default()
    }
    .to_raw()
}

/// `MAPDATA_PLANT_STAGE {0, 1, 2: the cell, 3: the state}` of a garden plant at `pos`, its state
/// left out at 0 (OBSERVED, the goldens' 709; the gardening design's R10), which the client writes
/// into the cell's state bits (FACT `FUN_14055c030`).
#[must_use]
pub fn plant_stage(pos: [i32; 3], state: u32) -> RawMessage {
    let [x, y, z] = pos.map(unless_zero);
    let state = (state != 0).then_some(state);
    let unknown_fields = Vec::new();
    wire::MapdataPlantStage {
        x,
        y,
        z,
        state,
        unknown_fields,
    }
    .to_raw()
}

/// `MAPDATA_BLOCK_DAMAGE` for the block at `pos`: a hit (positive `amount`) carries `hit`, field 4
/// and the acting entity, a regrowth (negative, about 5 s after the last hit) neither; field 5 is 1
/// in all of them (OBSERVED, s1-gameplay-messages section 6.2). The schema calls field 4
/// `max_health`, but the client never reads it (FACT, docs/research/protocol-map/mining.md section
/// 1.4), and the official server put the attack's power there (OBSERVED, section 1.5).
#[must_use]
pub fn block_damage(pos: [i32; 3], amount: i32, hit: Option<(u32, u64)>) -> RawMessage {
    let [x, y, z] = pos;
    wire::MapdataBlockDamage {
        x: unless_zero(x),
        y: unless_zero(y),
        z: unless_zero(z),
        amount: unless_zero(amount),
        max_health: hit.map(|(max, _)| max),
        unknown_5: Some(true),
        actor_entity_id: hit.map(|(_, actor)| actor),
        ..wire::MapdataBlockDamage::default()
    }
    .to_raw()
}

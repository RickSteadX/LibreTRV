// Ported from AallynReed/BetterTroveTools (P4), https://github.com/AallynReed/BetterTroveTools,
// commit 2f9e1a853dc3392aca22ee8a6c75b05c16f340fb, MIT License, Copyright (c) 2026-Present Aallyn Reed:
// utils/kiwi_blueprint/codec.py (blueprint_version, inflate_v5, is_empty_blueprint, _decode_v34,
// _decode_v5, decode_full, read_entity_records). See THIRD_PARTY_NOTICES.md. The port adds local
// checks (exact lengths, empty placeholders, the v4 tail) and leaves out P4's X mirror and its
// synthetic v3/v4 origin.

//! Blueprints (`.blueprint`, magic `kiwib`): voxel models in versions 3, 4 and 5.
//!
//! ```text
//! header = "kiwib" u32le version
//! v3     = uleb count, count x { svarint x, y, z, u16 type, u8 b, g, r, w }
//! v4     = v3, then one 0x00 byte
//! v5     = zlib (unfinished, like the archives) of
//!          i32 pos[3], i32 size[3], i32 count, i32 start, i32 delta[count-1],
//!          u16 type[count], u32 colour[count] (b, g, r, w), u32 n_entities, entity records
//!          count == 0: the payload is exactly 32 zero bytes (an empty placeholder)
//! ```
//!
//! Decoding is strict: every length must come out exactly. No bytes are left over, the entity
//! section ends at the last byte, and a placeholder is exactly 32 zero bytes. Everything is
//! bounds-checked, so a malformed file gives a [`BlueprintError`] rather than a panic. [`encode`]
//! writes v5 back as the game does.
//!
//! Coordinates are origin-relative in all versions: v5 stores local grid coordinates plus `pos`, the
//! position of local (0,0,0) relative to the model origin, and this module returns `pos + local`;
//! v3/v4 store origin-relative coordinates directly and no `pos`. There is no X mirror.

use std::collections::{BTreeMap, HashSet};

use serde::Serialize;
use thiserror::Error;

use crate::inflate::{self, InflateError};
use crate::reader::Reader;
use crate::varint::{VarintError, write_uleb, zigzag32};

/// The five magic bytes at the start of every blueprint.
pub const MAGIC: &[u8; 5] = b"kiwib";
/// Magic plus the `u32` version.
pub const HEADER_LEN: usize = 9;
/// Upper bound for an inflated v5 payload. The largest in 103-455 holds 434,485 voxels, about 4.3 MB.
pub const MAX_V5_PAYLOAD: usize = 64 << 20;

/// `pos`, `size` and `count`: the part of the v5 payload before `start`.
const V5_HEAD_LEN: usize = 28;
/// Where the `count` lies.
const V5_COUNT_AT: usize = V5_HEAD_LEN - 4;
/// Where the gaps start, after the `i32 start`.
const V5_GAPS_START: usize = V5_HEAD_LEN + 4;
/// Length of an empty v5 placeholder payload.
const V5_PLACEHOLDER_LEN: usize = 32;
/// Smallest v3/v4 voxel record: three one-byte svarints, a `u16` and four colour bytes.
const MIN_V34_RECORD: usize = 9;
/// Smallest entity record: three one-byte svarints and a one-byte length.
const MIN_ENTITY_RECORD: usize = 4;

/// A decoded blueprint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Blueprint {
    /// Format version: 3, 4 or 5.
    pub version: u32,
    /// v5 `pos`: where local (0,0,0) sits relative to the model origin. P4 treats the model origin as
    /// the attachment point. `None` for v3/v4, which store none; no origin is synthesised.
    pub origin: Option<[i32; 3]>,
    /// Origin-relative box: for v5 the declared grid `[pos, pos + size)`, for v3/v4 the extent of the
    /// voxels. `None` for an empty blueprint.
    pub bounds: Option<BoundingBox>,
    /// The voxels, in file order (v5: increasing linear index, X fastest, then Z, then Y).
    pub voxels: Vec<Voxel>,
    /// Placed-object records (v5 only; v3 has none and every v4 in 103-455 has an empty list).
    pub entities: Vec<BlueprintEntity>,
}

impl BlueprintEntity {
    /// The placed prefab named by the sub-message, as [`anchor_prefab`] reads it; `None` for bare
    /// records (`1E`).
    pub fn prefab_path(&self) -> Option<&str> {
        let doc = crate::binfab::parse_sections(&self.data);
        anchor_prefab(doc.root()?)
    }
}

/// The prefab an anchor's sub-message names: the first non-empty string of its fields 6, 0 and 2,
/// the form blueprint entities and placement materials share. `None` for a bare record.
#[must_use]
pub fn anchor_prefab<'a>(record: &crate::binfab::Object<'a>) -> Option<&'a str> {
    [6, 0, 2]
        .into_iter()
        .filter_map(|field| record.str(field))
        .find(|path| !path.is_empty())
}

/// The facing of an object on an anchor whose `w` bits 3 and 4 hold `turns`, in the blueprint's
/// frame. It is given as a placed object's quarter turns of -90 degrees of yaw each (trvd's
/// `placed_object_yaw`). The anchor's turns are quarters of +90 degrees from a yaw of 180 degrees. So 0 faces
/// 180 degrees, 1 faces 270 degrees, 2 faces 0 degrees and 3 faces 90 degrees.
#[must_use]
pub const fn anchor_object_turns(turns: u8) -> u8 {
    (6 - (turns & 3)) & 3
}

impl Blueprint {
    /// Whether the blueprint has no voxels and no entities (an empty placeholder).
    pub fn is_empty(&self) -> bool {
        self.voxels.is_empty() && self.entities.is_empty()
    }

    /// A v5 blueprint of `voxels` given in any order, a later voxel at a cell replacing an earlier
    /// one, and of `entities` as given. The origin and box are the voxels' extent; with no voxels
    /// it is the empty placeholder, origin (0, 0, 0).
    pub fn from_voxels(
        voxels: impl IntoIterator<Item = Voxel>,
        entities: Vec<BlueprintEntity>,
    ) -> Self {
        // (y, z, x) order is file order.
        let mut cells = BTreeMap::new();
        for voxel in voxels {
            cells.insert([voxel.pos[1], voxel.pos[2], voxel.pos[0]], voxel);
        }
        let voxels: Vec<Voxel> = cells.into_values().collect();
        let mut min = [i32::MAX; 3];
        let mut max = [i32::MIN; 3];
        for voxel in &voxels {
            for axis in 0..3 {
                min[axis] = min[axis].min(voxel.pos[axis]);
                max[axis] = max[axis].max(voxel.pos[axis]);
            }
        }
        let bounds = (!voxels.is_empty()).then_some(BoundingBox { min, max });
        Blueprint {
            version: 5,
            origin: Some(bounds.map_or([0; 3], |b| b.min)),
            bounds,
            voxels,
            entities,
        }
    }
}

/// An axis-aligned box of voxel cells; both corners are inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub struct BoundingBox {
    /// Lowest cell on each axis.
    pub min: [i32; 3],
    /// Highest cell on each axis.
    pub max: [i32; 3],
}

impl BoundingBox {
    /// Cells per axis.
    pub fn size(&self) -> [u64; 3] {
        [0, 1, 2].map(|axis| (i64::from(self.max[axis]) - i64::from(self.min[axis]) + 1) as u64)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub struct Voxel {
    /// Origin-relative cell (x, y, z). Y is up and Z points forward.
    pub pos: [i32; 3],
    /// Block (material) type, an open set: 21 solid, 18 glass, 54 tiled glass, 55 glowing solid,
    /// 56 glowing glass and internal types such as entity anchors.
    pub block_type: u16,
    /// Stored colour. For most non-authored types a near-black colour is a placeholder the game
    /// tints at runtime.
    pub colour: Colour,
    /// The fourth colour byte (`w` in P4): specular index on solids and opacity level on glass. On
    /// entity anchors it holds 0, 1, 8, 9, 16, 17, 24 or 25. Bits 3-4 are a quarter turn
    /// ([`anchor_object_turns`]) and bit 0 is probably a flag. It's carried through unchanged.
    pub flags: u8,
}

/// An RGB colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub struct Colour {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

/// A placed-object record of a v5 blueprint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BlueprintEntity {
    /// Origin-relative cell, in the same frame as the voxels (in the install, always on an occupied
    /// anchor voxel).
    pub pos: [i32; 3],
    /// The record's sub-message, a binfab object: usually field 6 = a `placeable/...` prefab path
    /// (see [`crate::binfab::parse_sections`]).
    pub data: Vec<u8>,
}

/// Why a blueprint could not be decoded. Offsets count from the start of the file for v3/v4 and
/// from the start of the inflated payload for v5.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum BlueprintError {
    /// A zero-length file (4 index entries in 103-455).
    #[error("empty file")]
    Empty,
    /// The file does not start with `kiwib`.
    #[error("not a kiwib blueprint")]
    BadMagic,
    /// A version other than 3, 4 or 5.
    #[error("unsupported blueprint version {0}")]
    UnsupportedVersion(u32),
    /// The data ends inside a field.
    #[error("truncated {what} at byte {offset}")]
    Truncated {
        /// The field being read.
        what: &'static str,
        /// Where it starts.
        offset: usize,
    },
    /// A varint field is malformed or wider than 32 bits.
    #[error("{what} at byte {offset}: {error}")]
    Varint {
        /// The field being read.
        what: &'static str,
        /// Where it starts.
        offset: usize,
        /// The varint failure.
        error: VarintError,
    },
    /// Bytes left over where the format ends.
    #[error("{count} unexpected bytes after the {what}")]
    TrailingBytes {
        /// The last structure read.
        what: &'static str,
        /// How many bytes are left.
        count: usize,
    },
    /// A v4 tail other than the single `0x00` byte: no v4 file with entities exists in 103-455, so
    /// their encoding is unknown.
    #[error("v4 tail of {0} bytes; only the empty entity list (one 0x00 byte) is known")]
    UnknownV4Tail(usize),
    /// The v5 body is not a valid zlib stream, or inflates past [`MAX_V5_PAYLOAD`].
    #[error("v5 body: {0}")]
    Inflate(#[from] InflateError),
    /// A v5 payload with `count == 0` that is not exactly 32 zero bytes.
    #[error("v5 payload with no voxels is not the 32-byte empty placeholder")]
    BadPlaceholder,
    /// A negative v5 voxel count.
    #[error("negative voxel count {0}")]
    NegativeCount(i32),
    /// A v5 grid size that is not positive on every axis, or too large to address.
    #[error("invalid v5 grid size {0:?}")]
    BadSize([i32; 3]),
    /// A v5 linear index outside the grid.
    #[error("voxel {voxel}: linear index {index} outside the {volume}-cell grid")]
    IndexOutOfRange {
        voxel: usize,
        index: i64,
        /// Cells in the grid.
        volume: i64,
    },
    /// A v5 gap of zero or less (in the install, indices always strictly increase).
    #[error("voxel {voxel}: linear index does not increase")]
    IndexNotIncreasing { voxel: usize },
    /// An origin-relative coordinate does not fit in 32 bits.
    #[error("coordinate outside the 32-bit range")]
    CoordinateOverflow,
}

/// Why a blueprint could not be encoded.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum EncodeError {
    /// A version other than 5, the only one written.
    #[error("blueprint version {0} is not written, only 5")]
    Version(u32),
    /// No box, a box that does not start at the origin, or one too large for the format's 32-bit
    /// fields.
    #[error("the box is missing, does not start at the origin or is too large")]
    BadBox,
    /// A voxel outside the box.
    #[error("voxel {0} lies outside the box")]
    OutsideBox(usize),
    /// A voxel that does not come after the one before it in file order.
    #[error("voxel {0} is out of file order")]
    OutOfOrder(usize),
    /// An entity record that stands on no voxel.
    #[error("entity {0} stands on no voxel")]
    Unanchored(usize),
    /// The compressor failed.
    #[error("deflate: {0}")]
    Deflate(String),
}

/// Reads the version from the 9-byte header.
pub fn version(data: &[u8]) -> Result<u32, BlueprintError> {
    if data.is_empty() {
        return Err(BlueprintError::Empty);
    }
    let magic_len = data.len().min(MAGIC.len());
    if data[..magic_len] != MAGIC[..magic_len] {
        return Err(BlueprintError::BadMagic);
    }
    let mut r = Reader::at(data, MAGIC.len());
    r.u32_le().ok_or(BlueprintError::Truncated {
        what: "header",
        offset: 0,
    })
}

/// Decodes a blueprint file.
pub fn decode(data: &[u8]) -> Result<Blueprint, BlueprintError> {
    match version(data)? {
        version @ (3 | 4) => decode_v34(data, version),
        5 => decode_v5(data),
        other => Err(BlueprintError::UnsupportedVersion(other)),
    }
}

fn varint_error(what: &'static str, offset: usize) -> impl FnOnce(VarintError) -> BlueprintError {
    move |error| BlueprintError::Varint {
        what,
        offset,
        error,
    }
}

fn svarint(r: &mut Reader<'_>, what: &'static str) -> Result<i32, BlueprintError> {
    let at = r.pos();
    r.svarint32().map_err(varint_error(what, at))
}

fn decode_v34(data: &[u8], version: u32) -> Result<Blueprint, BlueprintError> {
    let mut r = Reader::at(data, HEADER_LEN);
    let at = r.pos();
    let count = r.uleb32().map_err(varint_error("voxel count", at))? as usize;
    if count > r.remaining() / MIN_V34_RECORD {
        return Err(BlueprintError::Truncated {
            what: "voxel records",
            offset: r.pos(),
        });
    }
    let mut voxels = Vec::with_capacity(count);
    let mut min = [i32::MAX; 3];
    let mut max = [i32::MIN; 3];
    for _ in 0..count {
        let pos = [
            svarint(&mut r, "x")?,
            svarint(&mut r, "y")?,
            svarint(&mut r, "z")?,
        ];
        let at = r.pos();
        let truncated = BlueprintError::Truncated {
            what: "voxel type and colour",
            offset: at,
        };
        let block_type = r.u16_le().ok_or_else(|| truncated.clone())?;
        let [b, g, red, w] = r.array::<4>().ok_or(truncated)?;
        for axis in 0..3 {
            min[axis] = min[axis].min(pos[axis]);
            max[axis] = max[axis].max(pos[axis]);
        }
        voxels.push(Voxel {
            pos,
            block_type,
            colour: Colour { r: red, g, b },
            flags: w,
        });
    }
    match (version, r.rest()) {
        (3, []) | (4, [0]) => {}
        (3, rest) => {
            return Err(BlueprintError::TrailingBytes {
                what: "voxel records",
                count: rest.len(),
            });
        }
        (_, rest) => return Err(BlueprintError::UnknownV4Tail(rest.len())),
    }
    Ok(Blueprint {
        version,
        origin: None,
        bounds: (!voxels.is_empty()).then_some(BoundingBox { min, max }),
        voxels,
        entities: Vec::new(),
    })
}

fn decode_v5(data: &[u8]) -> Result<Blueprint, BlueprintError> {
    decode_v5_payload(&v5_payload(data)?)
}

/// The inflated payload of the v5 file `data`.
pub(crate) fn v5_payload(data: &[u8]) -> Result<Vec<u8>, BlueprintError> {
    let body = data.get(HEADER_LEN..).unwrap_or_default();
    // The arrays its header counts, and room for the entities of most files.
    let size = |start: &[u8]| {
        let count = Reader::at(start, V5_COUNT_AT).i32_le()?;
        let arrays = usize::try_from(count).ok()?.checked_mul(10)?;
        arrays.checked_add(V5_HEAD_LEN + 4096)
    };
    let payload = inflate::inflate_sized(body, 32 << 10, MAX_V5_PAYLOAD, size)?;
    Ok(payload.data)
}

fn coordinate(value: i64) -> Result<i32, BlueprintError> {
    i32::try_from(value).map_err(|_| BlueprintError::CoordinateOverflow)
}

/// Decodes an inflated v5 payload (everything after the 9-byte header, inflated).
pub fn decode_v5_payload(payload: &[u8]) -> Result<Blueprint, BlueprintError> {
    let Some(packed) = Packed::read(payload)? else {
        return Ok(Blueprint {
            version: 5,
            origin: Some([0; 3]),
            bounds: None,
            voxels: Vec::new(),
            entities: Vec::new(),
        });
    };
    let mut voxels = Vec::with_capacity(packed.len());
    packed.walk(|voxel| voxels.push(voxel))?;
    Ok(Blueprint {
        version: 5,
        origin: Some(packed.bounds.min),
        bounds: Some(packed.bounds),
        voxels,
        entities: packed.entities,
    })
}

/// An inflated v5 payload whose voxels are still packed, for a reader that walks them once and
/// keeps none.
pub(crate) struct Packed<'a> {
    /// The declared grid.
    pub(crate) bounds: BoundingBox,
    pub(crate) entities: Vec<BlueprintEntity>,
    /// The first voxel's linear index.
    start: i64,
    /// Each later voxel's distance from the one before it.
    gaps: &'a [[u8; 4]],
    types: &'a [[u8; 2]],
    colours: &'a [[u8; 4]],
}

impl<'a> Packed<'a> {
    /// The payload's header, arrays and entities; `None` for the empty placeholder.
    pub(crate) fn read(payload: &'a [u8]) -> Result<Option<Self>, BlueprintError> {
        let mut r = Reader::new(payload);
        let mut head = [0i32; 8];
        for value in &mut head {
            let at = r.pos();
            *value = r.i32_le().ok_or(BlueprintError::Truncated {
                what: "v5 header",
                offset: at,
            })?;
        }
        let [px, py, pz, sx, sy, sz, count, start] = head;
        let pos = [px, py, pz];
        let size = [sx, sy, sz];
        if count == 0 {
            // All 6,114 placeholders in 103-455 are exactly 32 zero bytes, with no entity section.
            if payload.len() == V5_PLACEHOLDER_LEN && payload.iter().all(|&b| b == 0) {
                return Ok(None);
            }
            return Err(BlueprintError::BadPlaceholder);
        }
        let count = usize::try_from(count).map_err(|_| BlueprintError::NegativeCount(count))?;
        if size.iter().any(|&s| s <= 0) {
            return Err(BlueprintError::BadSize(size));
        }
        let (wx, wy, wz) = (i64::from(sx), i64::from(sy), i64::from(sz));
        // Every linear index fits.
        if (wx * wz).checked_mul(wy).is_none() {
            return Err(BlueprintError::BadSize(size));
        }

        // Exact layout: 28 + 4*count (start and gaps) + 2*count (types) + 4*count (colours), then the
        // entity section.
        let arrays_end = count
            .checked_mul(10)
            .and_then(|n| n.checked_add(V5_HEAD_LEN))
            .filter(|&end| end <= payload.len())
            .ok_or(BlueprintError::Truncated {
                what: "voxel arrays",
                offset: payload.len(),
            })?;
        let gaps_end = V5_HEAD_LEN + 4 * count;
        let types_end = gaps_end + 2 * count;
        // Cannot fail after the `arrays_end` check; kept as errors rather than panicking slices.
        let truncated = || BlueprintError::Truncated {
            what: "voxel arrays",
            offset: payload.len(),
        };
        let (gaps, _) = payload
            .get(V5_GAPS_START..gaps_end)
            .ok_or_else(truncated)?
            .as_chunks::<4>();
        let (types, _) = payload
            .get(gaps_end..types_end)
            .ok_or_else(truncated)?
            .as_chunks::<2>();
        let (colours, _) = payload
            .get(types_end..arrays_end)
            .ok_or_else(truncated)?
            .as_chunks::<4>();

        // The far corner first: a voxel inside the grid then has no coordinate out of range.
        let max = [
            coordinate(i64::from(px) + wx - 1)?,
            coordinate(i64::from(py) + wy - 1)?,
            coordinate(i64::from(pz) + wz - 1)?,
        ];
        Ok(Some(Self {
            bounds: BoundingBox { min: pos, max },
            entities: decode_entities(payload, arrays_end, pos)?,
            start: i64::from(start),
            gaps,
            types,
            colours,
        }))
    }

    /// How many voxels it holds.
    pub(crate) fn len(&self) -> usize {
        self.types.len()
    }

    /// Gives `visit` each voxel in file order.
    pub(crate) fn walk(&self, mut visit: impl FnMut(Voxel)) -> Result<(), BlueprintError> {
        let [px, py, pz] = self.bounds.min;
        let [wx, wy, wz] = self.bounds.size().map(|side| side as i64);
        let plane = wx * wz;
        let volume = plane * wy;
        let mut index = self.start;
        // The row the last voxel was in: its first index, its y and its z. A division a row, not a
        // voxel.
        let (mut row, mut row_y, mut row_z) = (0, py, pz);
        let mut gaps = self.gaps.iter();
        for (k, (block_type, colour)) in self.types.iter().zip(self.colours).enumerate() {
            if k > 0 {
                let gap = gaps.next().map_or(0, |g| i32::from_le_bytes(*g));
                if gap < 1 {
                    return Err(BlueprintError::IndexNotIncreasing { voxel: k });
                }
                index = index.saturating_add(i64::from(gap));
            }
            if !(0..volume).contains(&index) {
                return Err(BlueprintError::IndexOutOfRange {
                    voxel: k,
                    index,
                    volume,
                });
            }
            if index >= row + wx {
                row = index - index % wx;
                row_y = py + (index / plane) as i32;
                row_z = pz + (index % plane / wx) as i32;
            }
            let [b, g, red, w] = *colour;
            visit(Voxel {
                pos: [px + (index - row) as i32, row_y, row_z],
                block_type: u16::from_le_bytes(*block_type),
                colour: Colour { r: red, g, b },
                flags: w,
            });
        }
        Ok(())
    }
}

/// `u32 count`, then `count` x { svarint x, y, z, uleb len, len bytes }, ending at the last byte.
fn decode_entities(
    payload: &[u8],
    start: usize,
    origin: [i32; 3],
) -> Result<Vec<BlueprintEntity>, BlueprintError> {
    let mut r = Reader::at(payload, start);
    let count = r.u32_le().ok_or(BlueprintError::Truncated {
        what: "entity count",
        offset: start,
    })? as usize;
    if count > r.remaining() / MIN_ENTITY_RECORD {
        return Err(BlueprintError::Truncated {
            what: "entity records",
            offset: r.pos(),
        });
    }
    let mut entities = Vec::with_capacity(count);
    for _ in 0..count {
        let local = [
            svarint(&mut r, "entity x")?,
            svarint(&mut r, "entity y")?,
            svarint(&mut r, "entity z")?,
        ];
        let at = r.pos();
        let len = r.uleb().map_err(varint_error("entity data length", at))?;
        let data = usize::try_from(len)
            .ok()
            .and_then(|len| r.take(len))
            .ok_or(BlueprintError::Truncated {
                what: "entity data",
                offset: at,
            })?;
        let mut pos = [0i32; 3];
        for axis in 0..3 {
            pos[axis] = coordinate(i64::from(origin[axis]) + i64::from(local[axis]))?;
        }
        entities.push(BlueprintEntity {
            pos,
            data: data.to_vec(),
        });
    }
    if !r.is_empty() {
        return Err(BlueprintError::TrailingBytes {
            what: "entity section",
            count: r.remaining(),
        });
    }
    Ok(entities)
}

/// Encodes a v5 blueprint as the game writes one: the payload [`decode`] reads, compressed at
/// level 9 into a zlib stream that ends in a sync flush and is never finished.
pub fn encode(bp: &Blueprint) -> Result<Vec<u8>, EncodeError> {
    if bp.version != 5 {
        return Err(EncodeError::Version(bp.version));
    }
    let payload = encode_v5_payload(bp)?;
    let body = inflate::deflate_unfinished(&payload, 9)
        .map_err(|e| EncodeError::Deflate(e.to_string()))?;
    let mut file = MAGIC.to_vec();
    file.extend_from_slice(&5u32.to_le_bytes());
    file.extend(body);
    Ok(file)
}

fn encode_v5_payload(bp: &Blueprint) -> Result<Vec<u8>, EncodeError> {
    if bp.voxels.is_empty() {
        return if bp.entities.is_empty() {
            Ok(vec![0; V5_PLACEHOLDER_LEN])
        } else {
            Err(EncodeError::Unanchored(0))
        };
    }
    let (Some(origin), Some(bounds)) = (bp.origin, bp.bounds) else {
        return Err(EncodeError::BadBox);
    };
    let [Ok(sx), Ok(sy), Ok(sz)] = bounds.size().map(i32::try_from) else {
        return Err(EncodeError::BadBox);
    };
    let (wx, plane) = (i64::from(sx), i64::from(sx) * i64::from(sz));
    if origin != bounds.min || plane.checked_mul(i64::from(sy)).is_none() {
        return Err(EncodeError::BadBox);
    }
    let field = |value: usize| i32::try_from(value).map_err(|_| EncodeError::BadBox);

    let mut out = Vec::with_capacity(V5_GAPS_START + 10 * bp.voxels.len());
    for value in origin.iter().chain(&[sx, sy, sz]) {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(&field(bp.voxels.len())?.to_le_bytes());
    // The first linear index, then the gap to each next one.
    let mut last = 0i64;
    for (k, voxel) in bp.voxels.iter().enumerate() {
        if (0..3).any(|axis| !(bounds.min[axis]..=bounds.max[axis]).contains(&voxel.pos[axis])) {
            return Err(EncodeError::OutsideBox(k));
        }
        let [x, y, z] = [0, 1, 2].map(|axis| i64::from(voxel.pos[axis] - origin[axis]));
        let index = x + z * wx + y * plane;
        if k > 0 && index <= last {
            return Err(EncodeError::OutOfOrder(k));
        }
        let gap = i32::try_from(index - last).map_err(|_| EncodeError::BadBox)?;
        out.extend_from_slice(&gap.to_le_bytes());
        last = index;
    }
    for voxel in &bp.voxels {
        out.extend_from_slice(&voxel.block_type.to_le_bytes());
    }
    for voxel in &bp.voxels {
        let Colour { r, g, b } = voxel.colour;
        out.extend_from_slice(&[b, g, r, voxel.flags]);
    }
    let cells: HashSet<[i32; 3]> = bp.voxels.iter().map(|v| v.pos).collect();
    out.extend_from_slice(&field(bp.entities.len())?.to_le_bytes());
    for (k, entity) in bp.entities.iter().enumerate() {
        if !cells.contains(&entity.pos) {
            return Err(EncodeError::Unanchored(k));
        }
        for (at, low) in entity.pos.iter().zip(origin) {
            write_uleb(u64::from(zigzag32(at - low)), &mut out);
        }
        write_uleb(entity.data.len() as u64, &mut out);
        out.extend_from_slice(&entity.data);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inflate::tests::sync_flushed;

    type Record = ([i32; 3], u16, [u8; 4]);

    fn v34(version: u32, voxels: &[Record], tail: &[u8]) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.extend_from_slice(&version.to_le_bytes());
        write_uleb(voxels.len() as u64, &mut out);
        for (pos, block_type, bgrw) in voxels {
            for c in pos {
                write_uleb(u64::from(zigzag32(*c)), &mut out);
            }
            out.extend_from_slice(&block_type.to_le_bytes());
            out.extend_from_slice(bgrw);
        }
        out.extend_from_slice(tail);
        out
    }

    /// A v5 payload for voxels given by linear index, plus entity records.
    fn v5_payload(
        pos: [i32; 3],
        size: [i32; 3],
        cells: &[(i32, u16, [u8; 4])],
        entities: &[([i32; 3], &[u8])],
    ) -> Vec<u8> {
        let mut out = Vec::new();
        for v in pos.iter().chain(&size) {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&(cells.len() as i32).to_le_bytes());
        out.extend_from_slice(&cells[0].0.to_le_bytes());
        for pair in cells.windows(2) {
            out.extend_from_slice(&(pair[1].0 - pair[0].0).to_le_bytes());
        }
        for (_, t, _) in cells {
            out.extend_from_slice(&t.to_le_bytes());
        }
        for (_, _, c) in cells {
            out.extend_from_slice(c);
        }
        out.extend_from_slice(&(entities.len() as u32).to_le_bytes());
        for (p, data) in entities {
            for c in p {
                write_uleb(u64::from(zigzag32(*c)), &mut out);
            }
            write_uleb(data.len() as u64, &mut out);
            out.extend_from_slice(data);
        }
        out
    }

    fn v5_file(payload: &[u8]) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.extend_from_slice(&5u32.to_le_bytes());
        out.extend(sync_flushed(payload, 9));
        out
    }

    #[test]
    fn decodes_v3_and_v4() {
        let voxels: &[Record] = &[
            ([-114, 0, 3], 21, [10, 20, 30, 7]),
            ([113, -5, 3], 55, [1, 2, 3, 0]),
        ];
        let v3 = decode(&v34(3, voxels, &[])).expect("v3");
        assert_eq!(v3.version, 3);
        assert_eq!(v3.origin, None);
        assert_eq!(
            v3.voxels[0],
            Voxel {
                pos: [-114, 0, 3],
                block_type: 21,
                colour: Colour {
                    r: 30,
                    g: 20,
                    b: 10
                },
                flags: 7
            }
        );
        assert_eq!(
            v3.bounds,
            Some(BoundingBox {
                min: [-114, -5, 3],
                max: [113, 0, 3]
            })
        );
        assert_eq!(v3.bounds.map(|b| b.size()), Some([228, 6, 1]));
        let v4 = decode(&v34(4, voxels, &[0])).expect("v4");
        assert_eq!((v4.version, &v4.voxels), (4, &v3.voxels));
        // Empty placeholders: v3 has nothing after the count, v4 the 0x00 byte.
        assert!(decode(&v34(3, &[], &[])).expect("empty v3").is_empty());
        assert!(
            decode(&v34(4, &[], &[0]))
                .expect("empty v4")
                .bounds
                .is_none()
        );
        // Exact length rule.
        assert_eq!(
            decode(&v34(3, voxels, &[0])),
            Err(BlueprintError::TrailingBytes {
                what: "voxel records",
                count: 1
            })
        );
        assert_eq!(
            decode(&v34(4, voxels, &[])),
            Err(BlueprintError::UnknownV4Tail(0))
        );
        assert_eq!(
            decode(&v34(4, voxels, &[1, 0])),
            Err(BlueprintError::UnknownV4Tail(2))
        );
    }

    #[test]
    fn decodes_v5_with_entities() {
        // A 3 x 2 x 4 grid (x, y, z): linear index = x + z*3 + y*12.
        let cells = [
            (0, 21, [1, 2, 3, 0]),
            (5, 4, [9, 9, 9, 24]),
            (23, 55, [0, 0, 255, 2]),
        ];
        let entity: &[u8] = b"\x68\x05place\x1e";
        let payload = v5_payload([-1, 0, -2], [3, 2, 4], &cells, &[([2, 0, 1], entity)]);
        assert_eq!(payload.len(), 28 + 10 * 3 + 4 + 4 + entity.len());
        let bp = decode(&v5_file(&payload)).expect("v5");
        assert_eq!(bp.origin, Some([-1, 0, -2]));
        assert_eq!(
            bp.bounds,
            Some(BoundingBox {
                min: [-1, 0, -2],
                max: [1, 1, 1]
            })
        );
        let positions: Vec<_> = bp.voxels.iter().map(|v| v.pos).collect();
        // index 0 -> (0,0,0); 5 -> x 2, z 1, y 0; 23 -> y 1, rem 11 -> z 3, x 2. Plus pos.
        assert_eq!(positions, [[-1, 0, -2], [1, 0, -1], [1, 1, 1]]);
        assert_eq!(bp.voxels[1].block_type, 4);
        assert_eq!(bp.voxels[1].flags, 24);
        assert_eq!(bp.voxels[2].colour, Colour { r: 255, g: 0, b: 0 });
        assert_eq!(
            bp.entities,
            vec![BlueprintEntity {
                pos: [1, 0, -1],
                data: entity.to_vec()
            }]
        );
        assert_eq!(bp.entities[0].prefab_path(), Some("place"));
        let field0 = BlueprintEntity {
            pos: [0; 3],
            data: b"\x08\x03npc\x1e".to_vec(),
        };
        assert_eq!(field0.prefab_path(), Some("npc"));
        // Field 0 empty: the base placeable in field 2 (after field 1, a fixed64).
        let mut data = vec![0x08, 0x00, 0x16];
        data.extend([0xFF; 8]);
        data.extend(b"\x28\x05place\x1e");
        let field2 = BlueprintEntity { pos: [0; 3], data };
        assert_eq!(field2.prefab_path(), Some("place"));
        let bare = BlueprintEntity {
            pos: [0; 3],
            data: vec![0x1E],
        };
        assert_eq!(bare.prefab_path(), None);
        // A single voxel has no gaps.
        let one = v5_payload([0, 0, 0], [1, 1, 1], &[(0, 21, [0; 4])], &[]);
        assert_eq!(one.len(), 28 + 10 + 4);
        assert_eq!(decode_v5_payload(&one).expect("one").voxels.len(), 1);
    }

    #[test]
    fn blueprint_round_trips() {
        // Out of file order, one cell given twice (the later wins), an entity on its anchor.
        let voxel = |pos, block_type, flags| Voxel {
            pos,
            block_type,
            colour: Colour { r: 9, g: 8, b: 7 },
            flags,
        };
        let built = Blueprint::from_voxels(
            [
                voxel([2, 1, -3], 21, 0),
                voxel([-1, 0, 4], 4, 8),
                voxel([2, 1, -3], 55, 2),
            ],
            vec![BlueprintEntity {
                pos: [-1, 0, 4],
                data: b"\x68\x05place\x1e".to_vec(),
            }],
        );
        assert_eq!(built.origin, Some([-1, 0, -3]));
        assert_eq!(built.bounds.map(|b| b.max), Some([2, 1, 4]));
        let file = encode(&built).expect("encode");
        assert_eq!(&file[..HEADER_LEN], b"kiwib\x05\0\0\0");
        assert!(file.ends_with(&[0x00, 0x00, 0xFF, 0xFF]), "never finished");
        let back = decode(&file).expect("decode");
        assert_eq!(back, built);
        assert_eq!(back.voxels[1].block_type, 55);

        // A file written the game's way comes back byte for byte, as does the empty placeholder.
        let cells = [(0, 21, [1, 2, 3, 0]), (5, 4, [9, 9, 9, 24])];
        let payload = v5_payload([4, -2, 0], [3, 2, 4], &cells, &[([2, 0, 1], b"\x1e")]);
        let file = v5_file(&payload);
        assert_eq!(encode(&decode(&file).expect("decode")), Ok(file));
        let empty = Blueprint::from_voxels([], Vec::new());
        assert_eq!(encode(&empty), Ok(v5_file(&[0; 32])));

        let mut stray = built.clone();
        stray.entities[0].pos = [0, 0, 0];
        assert_eq!(encode(&stray), Err(EncodeError::Unanchored(0)));
        let mut unordered = built;
        unordered.voxels.swap(0, 1);
        assert_eq!(encode(&unordered), Err(EncodeError::OutOfOrder(1)));
    }

    #[test]
    fn v5_placeholder_and_invariants() {
        let empty = decode(&v5_file(&[0; 32])).expect("placeholder");
        assert!(empty.is_empty());
        assert_eq!((empty.version, empty.bounds), (5, None));
        assert_eq!(
            decode_v5_payload(&[0; 36]),
            Err(BlueprintError::BadPlaceholder)
        );
        let mut nonzero = [0u8; 32];
        nonzero[0] = 1;
        assert_eq!(
            decode_v5_payload(&nonzero),
            Err(BlueprintError::BadPlaceholder)
        );

        let cells = [(0, 21, [0; 4]), (5, 21, [0; 4])];
        let good = v5_payload([0; 3], [3, 2, 4], &cells, &[]);
        let mut extra = good.clone();
        extra.push(0);
        assert_eq!(
            decode_v5_payload(&extra),
            Err(BlueprintError::TrailingBytes {
                what: "entity section",
                count: 1
            })
        );
        let repeat = v5_payload([0; 3], [3, 2, 4], &[(5, 21, [0; 4]), (5, 21, [0; 4])], &[]);
        assert_eq!(
            decode_v5_payload(&repeat),
            Err(BlueprintError::IndexNotIncreasing { voxel: 1 })
        );
        let outside = v5_payload([0; 3], [3, 2, 4], &[(0, 21, [0; 4]), (24, 21, [0; 4])], &[]);
        assert_eq!(
            decode_v5_payload(&outside),
            Err(BlueprintError::IndexOutOfRange {
                voxel: 1,
                index: 24,
                volume: 24
            })
        );
        let flat = v5_payload([0; 3], [3, 0, 4], &cells, &[]);
        assert_eq!(
            decode_v5_payload(&flat),
            Err(BlueprintError::BadSize([3, 0, 4]))
        );
        let huge = v5_payload([0; 3], [i32::MAX; 3], &cells, &[]);
        assert_eq!(
            decode_v5_payload(&huge),
            Err(BlueprintError::BadSize([i32::MAX; 3]))
        );
        let mut negative = good.clone();
        negative[24..28].copy_from_slice(&(-1i32).to_le_bytes());
        assert_eq!(
            decode_v5_payload(&negative),
            Err(BlueprintError::NegativeCount(-1))
        );
        let far = v5_payload([i32::MAX, 0, 0], [3, 2, 4], &cells, &[]);
        assert_eq!(
            decode_v5_payload(&far),
            Err(BlueprintError::CoordinateOverflow)
        );
    }

    #[test]
    fn header_errors() {
        assert_eq!(decode(&[]), Err(BlueprintError::Empty));
        assert_eq!(decode(b"kiwic\x05\0\0\0"), Err(BlueprintError::BadMagic));
        assert_eq!(decode(b"PK"), Err(BlueprintError::BadMagic));
        assert_eq!(
            decode(b"kiwi"),
            Err(BlueprintError::Truncated {
                what: "header",
                offset: 0
            })
        );
        assert_eq!(
            decode(b"kiwib\x06\0\0\0"),
            Err(BlueprintError::UnsupportedVersion(6))
        );
        assert!(matches!(
            decode(b"kiwib\x05\0\0\0\x78"),
            Err(BlueprintError::Truncated { .. })
        ));
        assert!(matches!(
            decode(b"kiwib\x05\0\0\0\x12\x34"),
            Err(BlueprintError::Inflate(_))
        ));
    }

    #[test]
    fn every_truncation_is_an_error() {
        let voxels: &[Record] = &[
            ([1, 2, 3], 21, [1, 2, 3, 4]),
            ([-300, 2, 70_000], 18, [5, 6, 7, 8]),
        ];
        for (version, tail) in [(3, &[][..]), (4, &[0][..])] {
            let file = v34(version, voxels, tail);
            for cut in 0..file.len() {
                assert!(decode(&file[..cut]).is_err(), "v{version} cut at {cut}");
            }
        }
        let cells = [(0, 21, [0; 4]), (7, 4, [0; 4])];
        let payload = v5_payload([1, 1, 1], [3, 2, 4], &cells, &[([0, 0, 0], b"\x1e")]);
        for cut in 0..payload.len() {
            if cut == 32 && payload[..32].iter().all(|&b| b == 0) {
                continue;
            }
            assert!(
                decode_v5_payload(&payload[..cut]).is_err(),
                "v5 cut at {cut}"
            );
        }
    }

    #[test]
    fn arbitrary_bytes_never_panic() {
        // Deterministic xorshift noise behind each header form.
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for round in 0..3000 {
            let len = (next() % 96) as usize;
            let noise: Vec<u8> = (0..len).map(|_| next() as u8).collect();
            let version = [3u32, 4, 5][round % 3];
            let mut file = MAGIC.to_vec();
            file.extend_from_slice(&version.to_le_bytes());
            file.extend_from_slice(&noise);
            let _ = decode(&file);
            let _ = decode_v5_payload(&noise);
        }
    }
}

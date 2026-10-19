//! `WORLD_NET_EVENT`: named game events with a typed parameter list, sent both ways on the world
//! connection (docs/research/p1-message-layer.md section 3.2, schema `messages/world.yaml`).
//!
//! The message carries the actor entity in field 0, the parameters in field 1, the event name in
//! field 2 and a per-name constant in field 4. The parameters are a `NetEventParams` blob
//! (`protocol/schemas/p1-103-453/blobs.yaml`, msg §1.11): `[kind as zigzag varint][value]` pairs up
//! to the end of the blob, with no count and no terminator. trove-codec keeps blobs as bytes, so
//! this module reads and writes the layout. trove-client has its own copy for the client side; one
//! codec in trove-codec could replace both.
//!
//! Source of every rule here: P1's encoder and parser as the message doc restates them. Nothing is
//! confirmed on the wire. Where troved departs from P1's parser it says so: an empty blob is no
//! parameters (P1's parser refuses it, its encoder writes it), and parsing stops at
//! [`MAX_PARAMS`] parameters.
//!
//! What troved does with an event is decided in `crate::world::game` and `crate::protocol`:
//! `SetClass` switches the player's class, every other name is logged and ignored.

use std::fmt;

use bytes::Bytes;
use trove_codec::wire::{Reader, Writer, zigzag_encode};

/// The event that switches the player's class (P1's hotkeys, msg §3.2).
pub const SET_CLASS: &str = "SetClass";

/// Field 4 of `SetClass`, "from real captures" according to P1 (msg §3.2).
pub const SET_CLASS_CONSTANT: u32 = 10;

/// Most parameters read from one blob. P1's events carry at most four; anything longer is refused
/// rather than parsed (troved's own bound).
pub const MAX_PARAMS: usize = 64;

/// Most entries of one vec3 array (kind 11). P1 never encodes one; troved's own bound.
pub const MAX_VEC3_ARRAY: u64 = 4096;

/// One parameter of a `NetEventParams` blob, by kind (blobs.yaml, `net_event_param_kind`).
#[derive(Clone, PartialEq)]
pub enum Param {
    /// Kind 0: a signed integer, zigzag varint.
    Int(i64),
    /// Kind 1: an unsigned integer or a bool, varint.
    Uint(u64),
    /// Kind 3: a signed 64-bit integer, 8 bytes little-endian.
    Int64(i64),
    /// Kind 4: a string, varint length and bytes. It may hold a player name, so `Debug` shows its
    /// length only.
    Text(Bytes),
    /// Kind 5: an `f32`, 4 bytes little-endian.
    F32(f32),
    /// Kind 6: an `f64`, 8 bytes little-endian.
    F64(f64),
    /// Kind 7: three `f32`, 12 bytes little-endian.
    Vec3f([f32; 3]),
    /// Kind 8: three zigzag varints.
    Vec3([i64; 3]),
    /// Kind 11: a varint count, then that many kind-8 vectors.
    Vec3Array(Vec<[i64; 3]>),
}

impl fmt::Debug for Param {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Int(value) => write!(f, "Int({value})"),
            Self::Uint(value) => write!(f, "Uint({value})"),
            Self::Int64(value) => write!(f, "Int64({value})"),
            Self::Text(text) => write!(f, "Text(<{} bytes>)", text.len()),
            Self::F32(value) => write!(f, "F32({value})"),
            Self::F64(value) => write!(f, "F64({value})"),
            Self::Vec3f(value) => write!(f, "Vec3f({value:?})"),
            Self::Vec3(value) => write!(f, "Vec3({value:?})"),
            Self::Vec3Array(values) => write!(f, "Vec3Array(<{} entries>)", values.len()),
        }
    }
}

impl Param {
    /// The kind number this parameter is written with.
    #[must_use]
    pub fn kind(&self) -> i64 {
        match self {
            Self::Int(_) => 0,
            Self::Uint(_) => 1,
            Self::Int64(_) => 3,
            Self::Text(_) => 4,
            Self::F32(_) => 5,
            Self::F64(_) => 6,
            Self::Vec3f(_) => 7,
            Self::Vec3(_) => 8,
            Self::Vec3Array(_) => 11,
        }
    }

    /// The value as a signed integer, for the integer kinds (a `Uint` above `i64::MAX` is not).
    #[must_use]
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int(value) | Self::Int64(value) => Some(*value),
            Self::Uint(value) => i64::try_from(*value).ok(),
            _ => None,
        }
    }
}

/// Why a parameter blob does not read. Messages name positions and kinds, never values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ParamsError {
    /// A kind P1's parser does not know: 2, 9, 10, 12 and up, or negative (msg §1.11).
    #[error("parameter {index} has kind {kind}, which no known parameter uses")]
    UnknownKind {
        /// The parameter's position.
        index: usize,
        /// The kind read.
        kind: i64,
    },
    /// The blob ends inside a parameter.
    #[error("parameter {index} is cut short")]
    Truncated {
        /// The parameter's position.
        index: usize,
    },
    /// More than [`MAX_PARAMS`] parameters.
    #[error("more than {MAX_PARAMS} parameters")]
    TooMany,
    /// A vec3 array longer than [`MAX_VEC3_ARRAY`] or than the blob could hold.
    #[error("parameter {index} is a vec3 array of more entries than the blob holds")]
    ArrayTooLong {
        /// The parameter's position.
        index: usize,
    },
}

/// Reads a `NetEventParams` blob. Never panics, whatever the input; work and memory are bounded by
/// the blob's size and [`MAX_PARAMS`].
///
/// # Errors
///
/// [`ParamsError`] for an unknown kind, a cut-short value, too many parameters or an oversized
/// array.
pub fn parse_params(blob: &[u8]) -> Result<Vec<Param>, ParamsError> {
    let mut reader = Reader::new(blob);
    let mut params = Vec::new();
    while !reader.is_empty() {
        let index = params.len();
        if index >= MAX_PARAMS {
            return Err(ParamsError::TooMany);
        }
        let short = |_| ParamsError::Truncated { index };
        let kind = reader.read_zigzag().map_err(short)?;
        let param = match kind {
            0 => Param::Int(reader.read_zigzag().map_err(short)?),
            1 => Param::Uint(reader.read_varint().map_err(short)?),
            3 => Param::Int64(i64::from_le_bytes(fixed(&mut reader, index)?)),
            4 => {
                let range = reader.read_length_delimited().map_err(short)?;
                Param::Text(Bytes::copy_from_slice(blob.get(range).unwrap_or_default()))
            }
            5 => Param::F32(f32::from_le_bytes(fixed(&mut reader, index)?)),
            6 => Param::F64(f64::from_le_bytes(fixed(&mut reader, index)?)),
            7 => {
                let bytes: [u8; 12] = fixed(&mut reader, index)?;
                let at = |i: usize| {
                    f32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]])
                };
                Param::Vec3f([at(0), at(4), at(8)])
            }
            8 => Param::Vec3(vec3(&mut reader, index)?),
            11 => {
                let count = reader.read_varint().map_err(short)?;
                // Each vector takes at least three bytes, so a count the rest cannot hold is
                // refused before anything is allocated.
                let fits = u64::try_from(reader.remaining() / 3).unwrap_or(u64::MAX);
                if count > MAX_VEC3_ARRAY || count > fits {
                    return Err(ParamsError::ArrayTooLong { index });
                }
                let mut vectors = Vec::with_capacity(usize::try_from(count).unwrap_or(0));
                for _ in 0..count {
                    vectors.push(vec3(&mut reader, index)?);
                }
                Param::Vec3Array(vectors)
            }
            other => return Err(ParamsError::UnknownKind { index, kind: other }),
        };
        params.push(param);
    }
    Ok(params)
}

fn fixed<const N: usize>(reader: &mut Reader<'_>, index: usize) -> Result<[u8; N], ParamsError> {
    let bytes = reader
        .read_slice(N)
        .map_err(|_| ParamsError::Truncated { index })?;
    let mut out = [0u8; N];
    out.copy_from_slice(bytes);
    Ok(out)
}

fn vec3(reader: &mut Reader<'_>, index: usize) -> Result<[i64; 3], ParamsError> {
    let mut out = [0i64; 3];
    for value in &mut out {
        *value = reader
            .read_zigzag()
            .map_err(|_| ParamsError::Truncated { index })?;
    }
    Ok(out)
}

/// Writes a `NetEventParams` blob, the inverse of [`parse_params`]. An empty list gives an empty
/// blob, as P1's encoder writes it (msg §1.11).
#[must_use]
pub fn encode_params(params: &[Param]) -> Vec<u8> {
    let mut out = Writer::with_capacity(4 * params.len());
    for param in params {
        out.zigzag(param.kind());
        match param {
            Param::Int(value) => {
                out.zigzag(*value);
            }
            Param::Uint(value) => {
                out.varint(*value);
            }
            Param::Int64(value) => {
                out.bytes(&value.to_le_bytes());
            }
            Param::Text(text) => {
                out.length_delimited(text);
            }
            Param::F32(value) => {
                out.bytes(&value.to_le_bytes());
            }
            Param::F64(value) => {
                out.bytes(&value.to_le_bytes());
            }
            Param::Vec3f(values) => {
                for value in values {
                    out.bytes(&value.to_le_bytes());
                }
            }
            Param::Vec3(values) => {
                for value in values {
                    out.zigzag(*value);
                }
            }
            Param::Vec3Array(vectors) => {
                out.varint(u64::try_from(vectors.len()).unwrap_or(u64::MAX));
                for vector in vectors {
                    for value in vector {
                        out.varint(zigzag_encode(*value));
                    }
                }
            }
        }
    }
    out.into_vec()
}

/// The class number of a `SetClass` event: its first parameter, an integer (P1 writes
/// `int class, uint 0`; msg §3.2). INFERRED: any integer kind is taken, and the second parameter,
/// whose meaning is unknown (P1 always sends 0), is ignored. `None` when the first parameter is
/// missing or not an integer.
#[must_use]
pub fn set_class_number(params: &[Param]) -> Option<i64> {
    params.first()?.as_i64()
}

/// The parameters troved writes for a `SetClass` event: P1's own `(int class, uint 0)`.
#[must_use]
pub fn set_class_params(class: i64) -> Vec<u8> {
    encode_params(&[Param::Int(class), Param::Uint(0)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_class_matches_p1s_bytes() {
        // msg §1.11: SetClass with params (int 11, uint 0) encodes as 00 16 02 00.
        assert_eq!(set_class_params(11), [0x00, 0x16, 0x02, 0x00]);
        let params = parse_params(&[0x00, 0x16, 0x02, 0x00]).unwrap();
        assert_eq!(params, [Param::Int(11), Param::Uint(0)]);
        assert_eq!(set_class_number(&params), Some(11));
        assert_eq!(set_class_number(&[Param::Uint(3)]), Some(3));
        assert_eq!(set_class_number(&[Param::Int64(-2)]), Some(-2));
        assert_eq!(set_class_number(&[Param::F32(1.0)]), None);
        assert_eq!(set_class_number(&[]), None);
        assert_eq!(set_class_number(&[Param::Uint(u64::MAX)]), None);
    }

    #[test]
    fn every_kind_round_trips() {
        let params = vec![
            Param::Int(-5),
            Param::Uint(1 << 40),
            Param::Int64(i64::MIN),
            Param::Text(Bytes::from_static(b"a name")),
            Param::F32(1.5),
            Param::F64(-2.25),
            Param::Vec3f([1.0, -2.0, 3.5]),
            Param::Vec3([-1, 0, i64::MAX]),
            Param::Vec3Array(vec![[1, 2, 3], [-4, -5, -6]]),
        ];
        let blob = encode_params(&params);
        assert_eq!(parse_params(&blob).unwrap(), params);
        assert!(parse_params(&[]).unwrap().is_empty(), "no parameters");
        assert!(encode_params(&[]).is_empty());
        // Text values never reach Debug output.
        assert_eq!(format!("{:?}", params[3]), "Text(<6 bytes>)");
    }

    #[test]
    fn hostile_blobs_are_refused_without_panicking() {
        // Kinds P1 does not know, negative kinds (odd first byte).
        for kind in [0x04u8, 0x12, 0x14, 0x18, 0x01, 0x7f] {
            assert!(matches!(
                parse_params(&[kind, 0, 0, 0]),
                Err(ParamsError::UnknownKind { index: 0, .. })
            ));
        }
        // Cut short at every possible place: a cut between two parameters leaves the ones
        // before it, any other cut is a truncated parameter.
        let params = [
            Param::Int64(7),
            Param::Text(Bytes::from_static(b"xyz")),
            Param::Vec3f([0.0; 3]),
        ];
        let blob = encode_params(&params);
        let boundaries = [9, 14];
        for len in 1..blob.len() {
            let result = parse_params(&blob[..len]);
            match boundaries.iter().position(|&end| end == len) {
                Some(index) => assert_eq!(result.unwrap(), params[..=index], "{len}"),
                None => assert!(
                    matches!(result, Err(ParamsError::Truncated { .. })),
                    "{len}: {result:?}"
                ),
            }
        }
        // A text length beyond the blob, a varint that never ends.
        assert!(parse_params(&[0x08, 0xff, 0xff, 0x01, b'a']).is_err());
        assert!(
            parse_params(&[
                0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01
            ])
            .is_err()
        );
        // An array count the blob cannot hold is refused before allocating.
        assert!(matches!(
            parse_params(&[0x16, 0xff, 0xff, 0xff, 0xff, 0x0f, 0, 0, 0]),
            Err(ParamsError::ArrayTooLong { index: 0 })
        ));
        // Too many parameters.
        let many = encode_params(&vec![Param::Uint(0); MAX_PARAMS + 1]);
        assert_eq!(parse_params(&many), Err(ParamsError::TooMany));
        let enough = encode_params(&vec![Param::Uint(0); MAX_PARAMS]);
        assert_eq!(parse_params(&enough).unwrap().len(), MAX_PARAMS);
    }

    #[test]
    fn arbitrary_bytes_never_panic() {
        // A deterministic sweep over short blobs and a pseudo-random long one.
        for a in 0..=255u8 {
            for b in [0u8, 1, 2, 0x16, 0x7f, 0x80, 0xff] {
                let _ = parse_params(&[a, b]);
                let _ = parse_params(&[a, b, a, b, 0x80]);
            }
        }
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let noise: Vec<u8> = (0..4096)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 24) as u8
            })
            .collect();
        for start in 0..64 {
            let _ = parse_params(&noise[start..]);
        }
    }
}

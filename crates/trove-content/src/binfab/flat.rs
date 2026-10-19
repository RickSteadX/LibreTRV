// Ported from AallynReed/BetterTroveTools (P4), https://github.com/AallynReed/BetterTroveTools,
// commit 2f9e1a853dc3392aca22ee8a6c75b05c16f340fb, MIT License, Copyright (c) 2026-Present Aallyn Reed:
// utils/binfab_reader.py (the wire table and parse_flat). See THIRD_PARTY_NOTICES.md. The stop rules and
// messages follow `strict_walk` in spikes/content_census.py (this project's own code), so the census
// example can be compared with it.

//! P4's flat reading of a binfab: a key, then a payload by wire type (0, 2 varint; 4 four bytes;
//! 6 eight bytes; 8 length-prefixed), with wire type E as a payload-less marker. Composites carry
//! their own element tokens, so this reading loses sync on most files (it reaches the end of 1,250
//! of 44,625 binfabs in 103-455, doc §4.4); it stops at the first nibble outside its table.

use std::fmt;

use super::Token;

/// One token of the flat reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlatToken<'a> {
    /// Offset of the key.
    pub offset: usize,
    /// The key.
    pub token: Token,
    /// Its payload.
    pub value: FlatValue<'a>,
}

/// The payload of a [`FlatToken`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlatValue<'a> {
    /// Wire types 0 and 2 (raw; wider values saturate at `u64::MAX`).
    Varint(u64),
    /// Wire type 4.
    Fixed32(u32),
    /// Wire type 6.
    Fixed64(u64),
    /// Wire type 8.
    Bytes(&'a [u8]),
    /// Wire type E: no payload in this reading.
    Marker,
}

/// Why the flat reading stopped. `Display` gives the census's wording.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlatStop {
    /// It reached the end of the data.
    End,
    /// A key with a wire type outside 0, 2, 4, 6, 8, E.
    WireType(u8),
    /// A varint ran into the end of the data.
    Truncated,
    /// A varint longer than ten bytes.
    TooLong,
    /// A payload ran past the end of the data.
    PastEnd,
}

impl fmt::Display for FlatStop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::End => f.write_str("end"),
            Self::WireType(wire) => write!(f, "wire type {wire:#x} outside the documented grammar"),
            Self::Truncated => f.write_str("truncated uleb128"),
            Self::TooLong => f.write_str("uleb128 longer than 10 bytes"),
            Self::PastEnd => f.write_str("field value runs past the end"),
        }
    }
}

/// Iterator over the flat tokens of `data`, from a start offset until the reading stops.
#[derive(Debug, Clone)]
pub struct Tokens<'a> {
    data: &'a [u8],
    pos: usize,
    stop: Option<FlatStop>,
}

/// Flat tokens of `data` from `start` (use the entity header's content start for entity prefabs).
pub fn tokens(data: &[u8], start: usize) -> Tokens<'_> {
    Tokens {
        data,
        pos: start.min(data.len()),
        stop: None,
    }
}

impl Tokens<'_> {
    /// Why the iteration ended, once it has.
    pub fn stop(&self) -> Option<FlatStop> {
        self.stop
    }

    /// The current offset: after the last token, or at the token that stopped the reading.
    pub fn offset(&self) -> usize {
        self.pos
    }
}

/// Reads a uleb of up to ten bytes into a `u128`, accepting what Python's unbounded integers accept,
/// so stop reasons match the census exactly.
fn wide_uleb(data: &[u8], pos: usize) -> Result<(u128, usize), FlatStop> {
    let mut value = 0u128;
    let mut at = pos;
    for shift in (0..70).step_by(7) {
        let Some(&byte) = data.get(at) else {
            return Err(FlatStop::Truncated);
        };
        at += 1;
        value |= u128::from(byte & 0x7F) << shift;
        if byte < 0x80 {
            return Ok((value, at));
        }
    }
    Err(FlatStop::TooLong)
}

fn saturate(value: u128) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}

impl<'a> Iterator for Tokens<'a> {
    type Item = FlatToken<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.stop.is_some() {
            return None;
        }
        let end = self.data.len();
        if self.pos >= end {
            self.stop = Some(FlatStop::End);
            return None;
        }
        match self.read(self.pos) {
            Ok((token, pos)) => {
                self.pos = pos;
                Some(token)
            }
            Err(stop) => {
                self.stop = Some(stop);
                None
            }
        }
    }
}

impl<'a> Tokens<'a> {
    fn read(&self, key_pos: usize) -> Result<(FlatToken<'a>, usize), FlatStop> {
        let end = self.data.len();
        let (key, mut pos) = wide_uleb(self.data, key_pos)?;
        let wire = (key & 0xF) as u8;
        let fixed = |pos: usize, len: usize| self.data.get(pos..pos + len).ok_or(FlatStop::PastEnd);
        let value = match wire {
            0x0 | 0x2 => {
                let (value, next) = wide_uleb(self.data, pos)?;
                pos = next;
                FlatValue::Varint(saturate(value))
            }
            0x4 => {
                let bytes = fixed(pos, 4)?;
                pos += 4;
                FlatValue::Fixed32(u32::from_le_bytes(
                    bytes.try_into().map_err(|_| FlatStop::PastEnd)?,
                ))
            }
            0x6 => {
                let bytes = fixed(pos, 8)?;
                pos += 8;
                FlatValue::Fixed64(u64::from_le_bytes(
                    bytes.try_into().map_err(|_| FlatStop::PastEnd)?,
                ))
            }
            0x8 => {
                let (len, next) = wide_uleb(self.data, pos)?;
                let len = usize::try_from(len)
                    .ok()
                    .filter(|&len| len <= end - next)
                    .ok_or(FlatStop::PastEnd)?;
                pos = next + len;
                FlatValue::Bytes(&self.data[next..pos])
            }
            0xE => FlatValue::Marker,
            other => return Err(FlatStop::WireType(other)),
        };
        let token = FlatToken {
            offset: key_pos,
            token: Token(saturate(key)),
            value,
        };
        Ok((token, pos))
    }
}

/// Summary of a flat reading, as `strict_walk` in `spikes/content_census.py` reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlatWalk {
    /// Tokens read (markers included).
    pub fields: usize,
    /// Wire-type-E markers among them.
    pub composite_markers: usize,
    /// Why the reading stopped.
    pub stop: FlatStop,
    /// Where: the end, or the key that stopped it.
    pub stop_offset: usize,
}

/// Runs the flat reading from `start` to its stop.
pub fn flat_walk(data: &[u8], start: usize) -> FlatWalk {
    let mut walk = tokens(data, start);
    let (mut fields, mut composite_markers) = (0, 0);
    for token in walk.by_ref() {
        fields += 1;
        if token.value == FlatValue::Marker {
            composite_markers += 1;
        }
    }
    FlatWalk {
        fields,
        composite_markers,
        stop: walk.stop().unwrap_or(FlatStop::End),
        stop_offset: walk.offset(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walks_the_p4_wire_table() {
        // f0 string "$Gun", f1 marker, f2 varint, f3 fixed32, f4 fixed64 then an odd nibble.
        let mut data = vec![
            0x08, 0x04, b'$', b'G', b'u', b'n', 0x1E, 0x20, 0x96, 0x01, 0x34, 1, 2, 3, 4, 0x46,
        ];
        data.extend([0; 8]);
        data.push(0x0B);
        let collected: Vec<_> = tokens(&data, 0).map(|t| (t.offset, t.value)).collect();
        assert_eq!(
            collected,
            [
                (0, FlatValue::Bytes(b"$Gun")),
                (6, FlatValue::Marker),
                (7, FlatValue::Varint(150)),
                (10, FlatValue::Fixed32(0x0403_0201)),
                (15, FlatValue::Fixed64(0)),
            ]
        );
        let walk = flat_walk(&data, 0);
        assert_eq!((walk.fields, walk.composite_markers), (5, 1));
        assert_eq!((walk.stop, walk.stop_offset), (FlatStop::WireType(0xB), 24));
        assert_eq!(
            walk.stop.to_string(),
            "wire type 0xb outside the documented grammar"
        );
    }

    #[test]
    fn stop_reasons_match_the_census() {
        let stop = |data: &[u8]| {
            let walk = flat_walk(data, 0);
            (walk.stop.to_string(), walk.stop_offset)
        };
        assert_eq!(stop(&[]), ("end".to_owned(), 0));
        assert_eq!(
            stop(&[0x00, 0x01, 0x00, 0x80]),
            ("truncated uleb128".to_owned(), 2)
        );
        assert_eq!(
            stop(&[0x08, 0x09, b'a']),
            ("field value runs past the end".to_owned(), 0)
        );
        assert_eq!(
            stop(&[0x00, 0x01, 0x04, 0x00]),
            ("field value runs past the end".to_owned(), 2)
        );
        assert_eq!(
            stop(&[0x80; 11]),
            ("uleb128 longer than 10 bytes".to_owned(), 0)
        );
        // Python accepts a tenth byte with high bits; so does this reading.
        let mut wide = vec![0x00];
        wide.extend([0xFF; 9]);
        wide.push(0x7F);
        assert_eq!(stop(&wide), ("end".to_owned(), wide.len()));
    }
}

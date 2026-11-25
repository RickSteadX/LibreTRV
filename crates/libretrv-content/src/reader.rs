//! Bounds-checked little-endian cursor shared by the format readers.

use crate::varint::{self, VarintError};

/// A position in a byte slice. Every read is bounds-checked: fixed-size reads return `None` when
/// the data ends, varint reads return the varint error, and the position never passes the end.
#[derive(Debug, Clone)]
pub(crate) struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    /// A reader positioned at `pos` (clamped to the end of `data`).
    pub(crate) fn at(data: &'a [u8], pos: usize) -> Self {
        Self {
            data,
            pos: pos.min(data.len()),
        }
    }

    pub(crate) fn pos(&self) -> usize {
        self.pos
    }

    pub(crate) fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.pos >= self.data.len()
    }

    /// The unread bytes.
    pub(crate) fn rest(&self) -> &'a [u8] {
        self.data.get(self.pos..).unwrap_or_default()
    }

    pub(crate) fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        let out = self.data.get(self.pos..end)?;
        self.pos = end;
        Some(out)
    }

    pub(crate) fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    pub(crate) fn u16_le(&mut self) -> Option<u16> {
        self.array().map(u16::from_le_bytes)
    }

    pub(crate) fn u32_le(&mut self) -> Option<u32> {
        self.array().map(u32::from_le_bytes)
    }

    pub(crate) fn i32_le(&mut self) -> Option<i32> {
        self.array().map(i32::from_le_bytes)
    }

    pub(crate) fn uleb(&mut self) -> Result<u64, VarintError> {
        let (value, len) = varint::read_uleb(self.rest())?;
        self.pos += len;
        Ok(value)
    }

    pub(crate) fn uleb32(&mut self) -> Result<u32, VarintError> {
        let (value, len) = varint::read_uleb32(self.rest())?;
        self.pos += len;
        Ok(value)
    }

    pub(crate) fn svarint32(&mut self) -> Result<i32, VarintError> {
        let (value, len) = varint::read_svarint32(self.rest())?;
        self.pos += len;
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_are_bounds_checked() {
        let mut r = Reader::new(&[1, 0, 2, 0, 0, 0, 0x85]);
        assert_eq!(r.u16_le(), Some(1));
        assert_eq!(r.u32_le(), Some(2));
        assert_eq!(r.u32_le(), None);
        assert_eq!(r.pos(), 6);
        assert_eq!(r.uleb(), Err(VarintError::Truncated));
        assert_eq!(r.pos(), 6);
        assert_eq!(r.take(2), None);
        assert_eq!(r.take(1), Some(&[0x85][..]));
        assert!(r.is_empty());
        assert_eq!(r.rest(), &[] as &[u8]);
        assert_eq!(Reader::at(&[1, 2], 9).remaining(), 0);
    }
}

//! The five-byte frame header, sent in clear (p1-frame-layer.md section 1).

use crate::error::FrameError;

/// Length of the clear-text frame header: a little-endian `u32` body length and one flag byte.
pub const HEADER_LEN: usize = 5;

/// AES block size and padding granule: every well-formed body is a non-zero multiple of it.
pub const BLOCK: usize = 16;

/// Largest body length accepted, inclusive: 16 MiB.
///
/// P1 refuses `len > 0x0100_0000`, so a body of exactly 16 MiB passes (p1-frame-layer.md
/// section 1). P1 then stalls the connection; this crate reports [`FrameError::Oversized`]
/// instead, and the connection should be closed. P1's cap is a placeholder until spike S2 has
/// measured real traffic; [`FrameConfig::max_body_len`](crate::FrameConfig::max_body_len)
/// can only tighten it.
pub const MAX_BODY_LEN: u32 = 0x0100_0000;

/// How the decrypted, unpadded body of a frame is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Flag {
    /// Flag 0: the body holds whole messages.
    Plain = 0,
    /// Flag 1: the body holds the next chunk of the direction's continuous zlib stream.
    Deflated = 1,
}

impl Flag {
    /// The flag's wire value.
    #[must_use]
    pub const fn to_byte(self) -> u8 {
        self as u8
    }
}

impl TryFrom<u8> for Flag {
    type Error = FrameError;

    /// Accepts 0 and 1. Any other value is [`FrameError::BadFlag`]; P1 decoded every value
    /// other than 1 as 0, which this crate does not port.
    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Plain),
            1 => Ok(Self::Deflated),
            value => Err(FrameError::BadFlag { value }),
        }
    }
}

impl From<Flag> for u8 {
    fn from(flag: Flag) -> Self {
        flag.to_byte()
    }
}

/// A frame header with a known flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FrameHeader {
    /// Number of body bytes after the header. This is the padded (and encrypted) length; for a
    /// [`Flag::Deflated`] frame it is the padded size of the compressed chunk, not the inflated
    /// size.
    pub body_len: u32,
    /// How the body is read.
    pub flag: Flag,
}

impl FrameHeader {
    /// Encodes the header as it appears on the wire.
    #[must_use]
    pub fn to_bytes(self) -> [u8; HEADER_LEN] {
        RawHeader::from(self).to_bytes()
    }

    /// Decodes a header and validates its flag. The body length is not checked against any
    /// limit here; [`FrameSplitter`](crate::FrameSplitter) does that.
    ///
    /// # Errors
    ///
    /// [`FrameError::BadFlag`] for a flag byte other than 0 or 1.
    pub fn from_bytes(bytes: [u8; HEADER_LEN]) -> Result<Self, FrameError> {
        RawHeader::from_bytes(bytes).validate()
    }
}

/// A frame header exactly as read from the wire, with the flag byte not yet validated, so that
/// lenient decoding can record an unknown flag instead of failing on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RawHeader {
    /// Number of body bytes after the header.
    pub body_len: u32,
    /// The flag byte as sent.
    pub flag: u8,
}

impl RawHeader {
    /// Decodes the five header bytes.
    #[must_use]
    pub fn from_bytes(bytes: [u8; HEADER_LEN]) -> Self {
        let [a, b, c, d, flag] = bytes;
        Self {
            body_len: u32::from_le_bytes([a, b, c, d]),
            flag,
        }
    }

    /// Encodes the header as it appears on the wire.
    #[must_use]
    pub fn to_bytes(self) -> [u8; HEADER_LEN] {
        let [a, b, c, d] = self.body_len.to_le_bytes();
        [a, b, c, d, self.flag]
    }

    /// Validates the flag byte.
    ///
    /// # Errors
    ///
    /// [`FrameError::BadFlag`] for a flag byte other than 0 or 1.
    pub fn validate(self) -> Result<FrameHeader, FrameError> {
        Ok(FrameHeader {
            body_len: self.body_len,
            flag: Flag::try_from(self.flag)?,
        })
    }
}

impl From<FrameHeader> for RawHeader {
    fn from(header: FrameHeader) -> Self {
        Self {
            body_len: header.body_len,
            flag: header.flag.to_byte(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_is_little_endian_length_then_flag() {
        let header = FrameHeader {
            body_len: 0x0001_0230,
            flag: Flag::Deflated,
        };
        assert_eq!(header.to_bytes(), [0x30, 0x02, 0x01, 0x00, 0x01]);
        assert_eq!(FrameHeader::from_bytes(header.to_bytes()).unwrap(), header);
    }

    #[test]
    fn only_flags_zero_and_one_are_valid() {
        assert_eq!(Flag::try_from(0).unwrap(), Flag::Plain);
        assert_eq!(Flag::try_from(1).unwrap(), Flag::Deflated);
        for value in 2..=u8::MAX {
            assert!(matches!(
                Flag::try_from(value),
                Err(FrameError::BadFlag { value: v }) if v == value
            ));
        }
        let raw = RawHeader::from_bytes([16, 0, 0, 0, 7]);
        assert_eq!(raw.body_len, 16);
        assert_eq!(raw.flag, 7);
        assert_eq!(raw.to_bytes(), [16, 0, 0, 0, 7]);
        assert!(matches!(
            raw.validate(),
            Err(FrameError::BadFlag { value: 7 })
        ));
    }
}

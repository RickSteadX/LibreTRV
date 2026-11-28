//! TRV wire protocol: the message envelope and fields, raw and schema-driven decoding, generated message
//! types, Glyph ticket parsing, redaction and framing-key loading.
//!
//! Layers, bottom up:
//!
//! - [`wire`]: varints, zigzag, tags, length-delimited payloads, and the payload of each wire;
//! - [`raw`]: [`RawMessage`] keeps every field with its exact wire, so parse then encode is
//!   byte-exact, floats and results read where [`WireHints`] from the schema say so;
//!   [`split_messages`] walks a segment payload and reports anomalies instead of panicking;
//! - [`limits`]: [`ParseLimits`] bound the memory parsing hostile input may take, with a strict
//!   preset for input that arrives before authentication;
//! - [`decode`](mod@decode): schema-driven decoding for tools and logs, sensitive values redacted in every output;
//! - [`blob`]: the marked parts of typed blobs (an entity's name inside a zlib blob, say), which decoding
//!   seals and redaction learns and overwrites;
//! - [`typed`] and [`generated`]: one Rust type per message, generated from `protocol/`, with each
//!   set's `HINTS` and its net events ([`NetEventSignature`]);
//! - [`netevent`]: the parameters of a net event (`WORLD_NET_EVENT` field 1), the one codec trvd,
//!   libretrv-client and libretrv-tools read and write them with;
//! - [`redact`]: per-message capture redaction with capture-wide [`Pseudonyms`];
//! - [`ticket`]: Glyph ticket parsing and placeholder tickets for our own test client;
//! - [`keys`]: the frame layer's AES key and IV, read from the user's install and checked against the
//!   profile's digests.
//!
//! The frame layer itself (AES-CFB, padding, zlib) lives in `libretrv-frame`; this crate starts at segment
//! plaintext.
//!
//! Message layout knowledge is ported from NepoOwen/trove-network-client (MIT, Copyright (c) 2026 NepoOwen,
//! commit aa286acc11c8436e4ac7015558404b04848be644) through docs/research/p1-message-layer.md; see
//! THIRD_PARTY_NOTICES.md. No code was copied.

// Lets generated code use `::libretrv_codec::...` paths both here and in other crates.
extern crate self as libretrv_codec;

pub mod blob;
pub mod decode;
pub mod generated;
pub mod keys;
pub mod limits;
pub mod netevent;
pub mod raw;
pub mod redact;
pub mod secret;
pub mod ticket;
pub mod typed;
pub mod wire;

#[cfg(test)]
mod budget_tests;

pub use bytes;
pub use libretrv_schema as schema;

pub use decode::{
    DecodedField, DecodedMessage, DecodedValue, Sensitive, UnknownField, decode, decode_with,
};
pub use keys::{
    FoundOffsets, FramingKeyMaterial, KeyError, find_framing_keys, load_framing_keys,
    load_framing_keys_from_secrets,
};
pub use limits::{FieldBudget, MAX_INLINE_DEPTH, ParseLimits};
pub use raw::{
    Anomaly, EncodeError, F32Bits, F64Bits, FieldScan, FieldsError, Hint, NoHints, RawField,
    RawMessage, RawValue, ResultValue, Split, SplitMessages, WireHints, encode_fields,
    parse_fields, parse_fields_hinted, parse_fields_hinted_with, parse_fields_with, scan_fields,
    scan_fields_hinted, scan_fields_hinted_with, scan_fields_with, split_messages,
    split_messages_hinted, split_messages_hinted_with, split_messages_with,
};
pub use redact::{Pseudonyms, RedactionReport, Redactor, Scope};
pub use secret::Secret;
pub use ticket::{
    ACTIVE, GlyphTicket, LocalTicket, SIGNING_KEY_LEN, SignedTicketError, TicketError,
    TicketFields, TicketIdentity, TicketParts, mint_local_ticket, mint_signed_ticket,
    verify_signed_ticket,
};
pub use typed::{
    Blob, EnvelopePayload, FieldSet, FieldSource, Message, NetEventSignature, TypedError,
};

/// Names the generated code refers to. Not a stable API.
#[doc(hidden)]
pub mod __gen {
    pub use crate::limits::{FieldBudget, ParseLimits};
    pub use crate::raw::{
        F32Bits, F64Bits, Hint, NoHints, RawField, RawMessage, RawValue, ResultValue, WireHints,
    };
    pub use crate::secret::Secret;
    pub use crate::typed::rt::*;
    pub use crate::typed::{
        Blob, EnvelopePayload, FieldSet, FieldSource, Message, NetEventSignature, TypedError,
    };
    pub use bytes::Bytes;
    pub use libretrv_schema::{ForceWire, ParamKind, Sensitivity};
}

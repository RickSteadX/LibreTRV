//! Headless protocol-level test client for our own server (troved).
//!
//! The client logs in the way the real client of build 103-455 did in the S1 capture
//! (docs/research/s2b-s7a-login-anatomy.md): the auth server (AS) handshake and login, the
//! session-data follow-ups, the world assignment in `NM_WORLD_INFO`, the world handshake, login
//! and channel join, and the post-login map-data connection, all over the frame layer of
//! `trove-frame` (AES-128-CFB128, X9.23 padding, per-direction zlib). In game it answers the AS
//! keepalives with its clock ping and echoes the map-data pings, moves with `MovementUpdate`
//! events, switches class, hands out typed events, and says goodbye with the logout notice.
//! Because it mirrors the real client, a server that serves it is exercised the way the real
//! client exercises it.
//!
//! # Safety promises
//!
//! - **Our servers only.** Every connection, including the world address the server sends, goes
//!   through the hard-coded destination guard in [`guard`]: loopback, RFC 1918, CGNAT
//!   `100.64.0.0/10`, `::1` and `fc00::/7` only, with no override of any kind. The runbooks'
//!   promise that `trove-hc` never talks to official servers rests on it.
//! - **No real credentials.** The only identity is a [`TestIdentity`]: an account id, a
//!   placeholder email and a ticket minted locally with [`trove_codec::mint_local_ticket`]. There
//!   is no way to load a ticket from a file, an argument or the environment.
//! - **No secrets in output.** Tickets, signatures and session tokens are held in
//!   [`trove_codec::Secret`] or zeroed-on-drop buffers, never logged and never written anywhere;
//!   traces and events carry type ids, names, lengths and timings only; `Debug` output of the
//!   identity and the configuration is redacted. Frame-layer internals (the deflater's window,
//!   socket buffers) are outside this crate's reach.
//! - **Bounded work.** Frame size, inflated size, messages per frame, fields per message (nested
//!   sequences included, counted before anything is allocated), nesting depth, messages before the
//!   client is in game, trace records and queued events are all limited ([`Limits`]), and every
//!   wait has a timeout ([`Timeouts`]). The parse limits are sized for the server traffic S1
//!   showed (INFERRED, see [`choices::MAX_FIELDS_PER_MESSAGE`]). Entities and update runs are read
//!   by trove-entity, whose grammar (trove-content's binfab reader) follows at most 64 levels of
//!   nesting and reserves room for at most 1,024 elements of a count a body declares before it
//!   reads them.
//!
//! # What is verified and what is not
//!
//! The frame layer, the message codec with its net-event parameter codec, and the entity reader
//! (trove-entity, against the component schema read from the 103-457 client) are tested in their
//! own crates, and troved encodes with the same ones: a fault in a shared encoding shows in the
//! byte forms the tests pin, not here. What the client does with what it reads is its own, in
//! [`choices`] and the state machine, so that it stays an independent check of the server's
//! behaviour. The conversation follows
//! one official session, S1 (docs/research/s1-capture-results.md), read through the `p1-103-455`
//! schema set; where S1 is silent it follows prior-art client P1 (NepoOwen/trove-network-client,
//! MIT; through `docs/research/p1-message-layer.md` and `docs/research/p1-frame-layer.md`). That
//! the real client accepts a server answering this way is spike S4's question. Choices the
//! sources do not settle are INFERRED. All of them, with their sources, live in one module,
//! [`choices`], so that the next capture changes one file:
//!
//! - frame use per message: the lead frames and which logins go compressed;
//! - the world assignment: the address form of `NM_WORLD_INFO` and the world id as the channel;
//! - what counts as a refused login, a rejected version, and the in-game condition;
//! - liveness: the clock ping answering the AS keepalives, the map-data ping echo;
//! - movement and entity layouts: `MovementUpdate`, and what the client takes from the transform
//!   and class components of entities and updates, which it reads through trove-entity;
//! - net events: `SetClass` and its three replies, interactions and item RPCs.
//!
//! # Using it
//!
//! [`Session`] drives the login step by step ([`Session::advance_to`], [`Session::step`]) or as
//! a whole ([`Session::login`]), keeping a [`Trace`] of every stage: messages sent and received
//! per connection, with timings. In game, [`Session::poll_event`] answers the server's liveness
//! messages and returns [`Event`]s, [`Session::send_movement`] sends a `MovementUpdate`, and
//! [`Session::send_net_event`] sends a named game event, such as [`Session::switch_class`]'s
//! `SetClass`. [`Session::close`] sends the logout notice and closes. The library takes the
//! frame layer's [`FramingKeys`] from the caller; `trove-hc` loads them from the install or a
//! secrets directory.
//!
//! The protocol state machine is sans-I/O (`machine.rs`); the session only moves bytes and
//! timers, so tests can drive the machine without sockets.

pub mod choices;
mod config;
mod conn;
mod error;
mod event;
pub mod guard;
mod identity;
mod machine;
mod names;
mod session;
mod trace;

pub use choices::{
    KeepalivePolicy, Logout, Movement, NetEvent, NetParam, Transform, Vec3, WorldAddress,
};
pub use config::{ClientConfig, Limits, MAX_VERSION_LEN, Timeouts};
pub use error::ClientError;
pub use event::{CellChange, ColumnBlob, Event};
pub use guard::{CheckedAddr, CheckedTarget, GuardError, Host};
pub use identity::{IdentityError, TestIdentity, is_placeholder_email, placeholder_email};
pub use names::type_name;
pub use session::{CloseSummary, Flow, Flows, Session, Traffic};
pub use trace::{Conn, FrameKind, MessageRecord, Stage, StageRecord, Trace};
pub use trove_frame::FramingKeys;

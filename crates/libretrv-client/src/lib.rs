//! Headless protocol-level test client for our own server (trvd).
//!
//! The client logs in the way the real client of build 103-455 did in the S1 capture
//! (docs/research/s2b-s7a-login-anatomy.md), over the frame layer of `libretrv-frame`, and in game
//! answers the liveness messages, moves, switches class, hands out typed events and says goodbye
//! with the logout notice, so that a server that serves it is exercised the way the real client
//! exercises it.
//!
//! # Safety promises
//!
//! - **Our servers only.** Every connection, including the world address the server sends, goes
//!   through the hard-coded destination guard in [`guard`]: loopback, RFC 1918, CGNAT
//!   `100.64.0.0/10`, `::1` and `fc00::/7` only, with no override of any kind. The runbooks'
//!   promise that `trv-hc` never talks to official servers rests on it.
//! - **No real credentials.** The only identity is a [`TestIdentity`]: an account id, a
//!   placeholder email and a ticket minted locally with [`libretrv_codec::mint_local_ticket`]. There
//!   is no way to load a ticket from a file, an argument or the environment.
//! - **No secrets in output.** Tickets, signatures and session tokens are held in
//!   [`libretrv_codec::Secret`] or zeroed-on-drop buffers, never logged and never written anywhere;
//!   traces and events carry type ids, names, lengths and timings only; `Debug` output of the
//!   identity and the configuration is redacted. Frame-layer internals (the deflater's window,
//!   socket buffers) are outside this crate's reach.
//! - **Bounded work.** Frames, messages, fields (counted before anything is allocated), nesting,
//!   trace records and queued events are all limited ([`Limits`]), and every wait has a timeout
//!   ([`Timeouts`]). The parse limits are sized for the server traffic S1 showed (INFERRED, see
//!   [`choices::MAX_FIELDS_PER_MESSAGE`]). Entities are read by libretrv-entity, whose grammar follows
//!   at most 64 levels of nesting and reserves room for at most 1,024 elements of a declared count.
//!
//! # What is verified and what is not
//!
//! The frame layer, the message codec and the entity reader are tested in their own crates, and
//! trvd encodes with the same ones. What the client does with what it reads is its own, so that
//! it stays an independent check of the server's behaviour. The conversation follows one official
//! session, S1 (docs/research/s1-capture-results.md), and where S1 is silent prior-art client P1
//! (NepoOwen/trove-network-client, MIT; through `docs/research/p1-message-layer.md` and
//! `docs/research/p1-frame-layer.md`). Choices the sources do not settle are INFERRED; all of them,
//! with their sources, live in [`choices`], so that the next capture changes one file.
//!
//! # Using it
//!
//! [`Session`] drives the login step by step ([`Session::advance_to`], [`Session::step`]) or whole
//! ([`Session::login`]), keeping a [`Trace`] of every stage. In game, [`Session::poll_event`]
//! answers the server's liveness messages and returns [`Event`]s, and [`Session::send_movement`]
//! and [`Session::send_net_event`] send. The caller gives the frame layer's [`FramingKeys`].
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
mod session;
mod trace;

pub use choices::msgs::type_name;
pub use choices::{
    KeepalivePolicy, Logout, Movement, NetEvent, NetParam, Transform, Vec3, WorldAddress,
};
pub use config::{ClientConfig, KeyExchange, Limits, MAX_VERSION_LEN, Timeouts};
pub use error::ClientError;
pub use event::{CellChange, ColumnBlob, Event};
pub use guard::{CheckedAddr, CheckedTarget, GuardError, Host};
pub use identity::{IdentityError, TestIdentity, is_placeholder_email, placeholder_email};
pub use libretrv_frame::FramingKeys;
pub use session::{CloseSummary, Flow, Flows, Session, Traffic};
pub use trace::{Conn, FrameKind, MessageRecord, Stage, StageRecord, Trace};

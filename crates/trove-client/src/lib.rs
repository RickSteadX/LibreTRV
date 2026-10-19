//! Headless protocol-level test client for our own server (troved).
//!
//! The client logs in the way the game client does, as far as prior art and static analysis tell
//! (docs/07-test-client.md): the auth server (AS) handshake and login, the world assignment in
//! `NET_NM`, the world handshake, login and channel join, and the post-login map-data
//! connection, all over the frame layer of `trove-frame` (AES-128-CFB128, X9.23 padding,
//! per-direction zlib). In game it sends movement, answers keepalives and hands out typed events.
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
//!   wait has a timeout ([`Timeouts`]). The parse limits are sized for real server traffic, whose
//!   largest messages are still unknown (INFERRED, see [`choices::MAX_FIELDS_PER_MESSAGE`]).
//!
//! # What is verified and what is not
//!
//! The frame layer and the message codec are tested against P1-derived vectors in their own
//! crates. The login sequence itself is **not confirmed on the wire**: it follows prior-art client
//! P1 (NepoOwen/trove-network-client, MIT; through `docs/research/p1-message-layer.md` and
//! `docs/research/p1-frame-layer.md`) and is UNVERIFIED until spikes S2, S2b and S4 decrypt a real
//! session. Choices the notes do not settle are INFERRED. All of them, with their sources, live in
//! one module, [`choices`], so that the first capture changes one file:
//!
//! - frame use per message: P1's lead frames and which logins go compressed;
//! - where the world address and channel id are found in `NET_NM` (INFERRED rule);
//! - what counts as a login refusal (INFERRED), version rejection, and the in-game condition;
//! - keepalive answering (INFERRED: echo in game; P1 ignores them);
//! - movement and entity layouts (INFERRED: no layout is known for the position and rotation
//!   ticks);
//! - net events: P1's `SetClass`, and troved's way of telling another player's class (INFERRED).
//!
//! # Using it
//!
//! [`Session`] drives the login step by step ([`Session::advance_to`], [`Session::step`]) or as
//! a whole ([`Session::login`]), keeping a [`Trace`] of every stage: messages sent and received
//! per connection, with timings. In game, [`Session::poll_event`] answers keepalives and returns
//! [`Event`]s, [`Session::send_movement`] sends position and rotation, and
//! [`Session::send_net_event`] sends a named game event, such as [`Session::switch_class`]'s
//! `SetClass`. The library takes the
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

pub use choices::{KeepalivePolicy, Movement, NetEvent, NetParam, Vec3, WorldAddress};
pub use config::{ClientConfig, Limits, MAX_VERSION_LEN, Timeouts};
pub use error::ClientError;
pub use event::Event;
pub use guard::{CheckedAddr, CheckedTarget, GuardError, Host};
pub use identity::{IdentityError, TestIdentity, is_placeholder_email, placeholder_email};
pub use names::type_name;
pub use session::{CloseSummary, Session};
pub use trace::{Conn, FrameKind, MessageRecord, Stage, StageRecord, Trace};
pub use trove_frame::FramingKeys;

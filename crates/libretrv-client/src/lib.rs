//! Headless protocol-level test client for trvd.
//!
//! It follows one official session, S1, and where S1 is silent the prior-art client P1
//! (NepoOwen/trove-network-client, MIT; see `THIRD_PARTY_NOTICES.md`). Choices the sources do not
//! settle live in [`choices`], each with its source.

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

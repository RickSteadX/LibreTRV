//! The private Delve Gateway on the wire (D7, plan §D7; gap-1-9 §3, gap-2-2 §1.3).
//!
//! | what | form | marks |
//! |---|---|---|
//! | the gateway | its 0x3b4 s1 ([`GatewayFields`]): at placement every field off the prefab's default in field order ([`GatewayFields::placed`]), then only what changed ([`gateway_update`]) | FACT the fields; OBSERVED the placement keys `16 24 be04 58 60 70 be0a be0b c001 f401 8402 9002` and the updates `1e 24 00c08f44 70 2e 1e` (depth 23), `1e 24 00e04445 30 02 70 7e 1e` (depth 63 with ready) |
//! | the queue flag | own 0x7d6 {1: queued} ([`queue_flag`]) | OBSERVED |
//! | the throttle at placement | own 0x2f0 f1 {f2 the time, f3 the level} ([`throttle_placed`]) | OBSERVED f3 0.0, f2 the placement |
//! | the answers | `WORLD_LOC_NOTIFICATION {0: true, 1: key, 3: -65536, 4: args}`; GetReady without f0 ([`notice`]) | OBSERVED |
//! | the requests | `UpdateDepth (int64 gateway, int depth)`, `OnReady (int64, int)`, `OnRush (int64)` on registry index 1003 (0x7d6), c2s only ([`gateway_params`]) | OBSERVED `06` + 8 bytes, `00` + zigzag (`2e` 23, `7e` 63, `fc01` 126) |
//!
//! The events and their component are stand-ins for D0b's (`net_event`): the exe's table names no
//! component for them, so field 4 is matched here.

use libretrv_codec::RawMessage;
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_entity::{Delta, Obj, UpdateBuilder, Val};
use libretrv_world::delves::ForcedEntry;

use crate::world::net_event::Param;

/// The gateway's component (registry 474).
pub const GATEWAY_COMPONENT: u64 = 0x3b4;

/// The player's matchmaking queue component (registry 1003): f0 in the PvP queue, f1 in a delve's.
pub const QUEUE_COMPONENT: u64 = 0x7d6;

/// The world-join throttle's component (registry 376), own only.
pub const THROTTLE_COMPONENT: u64 = 0x2f0;

/// Field 4 of the gateway's requests: 0x7d6's registry index (OBSERVED).
pub const QUEUE_EVENTS: u32 = 1003;

/// `UpdateDepth (int64 gateway, int depth)`: the owner stepped the selector.
pub const UPDATE_DEPTH: &str = "UpdateDepth";

/// `OnReady (int64 gateway, int depth)`: the owner's Ready.
pub const ON_READY: &str = "OnReady";

/// `OnRush (int64 gateway)`: the owner's Rush.
pub const ON_RUSH: &str = "OnRush";

/// The gateway's requests trvd serves, each on [`QUEUE_EVENTS`].
pub const EVENTS: [&str; 3] = [UPDATE_DEPTH, ON_READY, ON_RUSH];

/// "You have been queued to delve." (FACT the key; OBSERVED its form).
pub const QUEUED: &str = "$Matchmaker_Delve_Queued";

/// The queue left (FACT; OBSERVED at each rush).
pub const REMOVED: &str = "$Matchmaker_Delve_RemovedFromQueue";

/// The rusher's line at its rush (FACT; OBSERVED).
pub const FORCED: &str = "$Matchmaker_ForcedQueueSuccessful";

/// A depth or a Ready taken (FACT; OBSERVED).
pub const UPDATE_SUCCESS: &str = "$Matchmaker_UpdateQueue_Success";

/// "Get ready, {0} is going to rush the delve with {1} players." (FACT; OBSERVED without f0).
pub const GET_READY: &str = "$DelveMatchmaker_GetReady";

/// The 0x3b4 s1 field numbers (FACT the schema; meanings hub-flow §4).
#[allow(missing_docs)]
pub mod field {
    pub const OWNER: u64 = 1;
    pub const SCORE: u64 = 2;
    pub const READY: u64 = 3;
    pub const MEMBERS: u64 = 4;
    pub const NAME: u64 = 5;
    pub const MIN_DEPTH: u64 = 6;
    pub const DEPTH: u64 = 7;
    pub const LAUNCHED: u64 = 8;
    pub const FORCED: u64 = 10;
    pub const SIGN: u64 = 11;
    pub const TIER: u64 = 12;
    pub const RUSHED: u64 = 14;
    pub const MAX: u64 = 15;
    pub const MIN: u64 = 16;
    pub const PERMISSION: u64 = 17;
    pub const CAP: u64 = 18;
}

/// The s1 fields trvd writes, in field order.
const WRITTEN: [u64; 16] = [
    field::OWNER,
    field::SCORE,
    field::READY,
    field::MEMBERS,
    field::NAME,
    field::MIN_DEPTH,
    field::DEPTH,
    field::LAUNCHED,
    field::FORCED,
    field::SIGN,
    field::TIER,
    field::RUSHED,
    field::MAX,
    field::MIN,
    field::PERMISSION,
    field::CAP,
];

/// A gateway's 0x3b4 s1 as trvd keeps it (hub-flow §4).
#[derive(Debug, Clone, PartialEq)]
pub struct GatewayFields {
    /// s1: the owner's account.
    pub owner: i64,
    /// s2: the score launched, 50·depth; Σ until the depth is stepped.
    pub score: f32,
    /// s3: Ready sent.
    pub ready: bool,
    /// s4: the queued players' accounts.
    pub members: Vec<i64>,
    /// s5: the owner's name.
    pub name: String,
    /// s6: the least depth, the item's 0x3da f0.
    pub min_depth: i64,
    /// s7: the depth selected.
    pub depth: i64,
    /// s8: launched, its delve generating.
    pub launched: bool,
    /// s10: the item's forced entries.
    pub forced: Vec<ForcedEntry>,
    /// s11: the sign's lines.
    pub sign: Vec<String>,
    /// s12: the tier, 0x3da f2.
    pub tier: i64,
    /// s14: Rush sent.
    pub rushed: bool,
    /// s15: the group's private score Σ.
    pub max: f32,
    /// s16: 50·s6.
    pub min: f32,
    /// s17: `KCreateWorldPermission`, 0 Allowed, 1 Denied_Throttled.
    pub permission: i64,
    /// s18: Max Floors, 0x3da f3.
    pub cap: i64,
}

impl GatewayFields {
    /// Field `num`'s value.
    fn value(&self, num: u64) -> Option<Val> {
        let ints = |values: &[i64]| Val::List(values.iter().copied().map(Val::I64).collect());
        Some(match num {
            field::OWNER => Val::I64(self.owner),
            field::SCORE => Val::F32(self.score),
            field::READY => Val::Bool(self.ready),
            field::MEMBERS => ints(&self.members),
            field::NAME => Val::Str(self.name.clone()),
            field::MIN_DEPTH => Val::Int(self.min_depth),
            field::DEPTH => Val::Int(self.depth),
            field::LAUNCHED => Val::Bool(self.launched),
            field::FORCED => Val::List(self.forced.iter().map(forced_entry).collect()),
            field::SIGN => Val::List(self.sign.iter().cloned().map(Val::Str).collect()),
            field::TIER => Val::Int(self.tier),
            field::RUSHED => Val::Bool(self.rushed),
            field::MAX => Val::F32(self.max),
            field::MIN => Val::F32(self.min),
            field::PERMISSION => Val::Int(self.permission),
            field::CAP => Val::Int(self.cap),
            _ => return None,
        })
    }

    /// Whether field `num` holds the placed prefab's default (FACT, the install's interactables:
    /// s1 −1, s2 −1, s6 −1, s7 −1, s12 0, s15 5500, s16 50, s17 −1, s18 77, the rest empty).
    fn is_default(&self, num: u64) -> bool {
        match num {
            field::OWNER => self.owner == -1,
            field::MIN_DEPTH => self.min_depth == -1,
            field::DEPTH => self.depth == -1,
            field::SCORE => self.score == -1.0,
            field::READY => !self.ready,
            field::MEMBERS => self.members.is_empty(),
            field::NAME => self.name.is_empty(),
            field::LAUNCHED => !self.launched,
            field::FORCED => self.forced.is_empty(),
            field::SIGN => self.sign.is_empty(),
            field::TIER => self.tier == 0,
            field::RUSHED => !self.rushed,
            field::MAX => self.max == 5500.0,
            field::MIN => self.min == 50.0,
            field::PERMISSION => self.permission == -1,
            field::CAP => self.cap == 77,
            _ => true,
        }
    }

    /// The fields of the placement's update and of a later player's spawn: each off the prefab's
    /// default, in field order (OBSERVED, gap-2-2 §1.3).
    #[must_use]
    pub fn placed(&self) -> Vec<u64> {
        (WRITTEN.iter().copied())
            .filter(|&num| !self.is_default(num))
            .collect()
    }
}

/// An element of s10, the item's 0x3da f1 entry (`class_1409338d0` {0 name, 1 location, 2
/// frequency}).
fn forced_entry(entry: &ForcedEntry) -> Val {
    let entry = Obj::new()
        .with(0, Val::Str(entry.name.clone()))
        .with(1, Val::Int(entry.location))
        .with(2, Val::Int(entry.frequency));
    Val::Obj(entry)
}

/// The 0x3b4 delta of `fields`' s1 fields `nums`, in the order given.
#[must_use]
pub fn gateway_delta(fields: &GatewayFields, nums: &[u64]) -> Delta {
    let mut delta = Delta::new(GATEWAY_COMPONENT).expect("0x3b4 is in the schema");
    for &num in nums {
        if let Some(value) = fields.value(num) {
            delta
                .set_in(1, num, value)
                .expect("the gateway's fields are in the schema");
        }
    }
    delta
}

/// `WORLD_ENTITY_UPDATE` of the gateway `entity` with [`gateway_delta`].
#[must_use]
pub fn gateway_update(entity: u64, fields: &GatewayFields, nums: &[u64]) -> RawMessage {
    one_delta(entity, &gateway_delta(fields, nums))
}

/// Own 0x7d6 {1: `queued`}: in a delve's queue.
#[must_use]
pub fn queue_flag(own: u64, queued: bool) -> RawMessage {
    let mut delta = Delta::new(QUEUE_COMPONENT).expect("0x7d6 is in the schema");
    delta.set(1, Val::Bool(queued)).expect("0x7d6 f1 is a bool");
    one_delta(own, &delta)
}

/// Own 0x2f0 f1 {f2 `at`, a FILETIME, f3 `level`}: the world-creation throttle as the placement
/// settled it.
#[must_use]
pub fn throttle_placed(own: u64, at: i64, level: f32) -> RawMessage {
    let mut delta = Delta::new(THROTTLE_COMPONENT).expect("0x2f0 is in the schema");
    let bucket = Obj::new().with(2, Val::I64(at)).with(3, Val::F32(level));
    delta
        .set(1, Val::Obj(bucket))
        .expect("0x2f0 f1 is the bucket");
    one_delta(own, &delta)
}

fn one_delta(entity: u64, delta: &Delta) -> RawMessage {
    let mut run = UpdateBuilder::new();
    run.push_delta(delta);
    crate::protocol::entity_update(entity, &[run.bytes()])
}

/// `WORLD_LOC_NOTIFICATION {0: true, 1: key, 3: -65536, 4: args}`, f0 left out without `flag`
/// (GetReady's form).
#[must_use]
pub fn notice(key: &str, args: &[String], flag: bool) -> RawMessage {
    use libretrv_codec::Message;
    wire::WorldLocNotification {
        unknown_0: flag.then_some(true),
        key: key.to_owned(),
        unknown_3: Some(crate::protocol::SYSTEM_LINE_KIND),
        unknown_4: Some(args.to_vec()),
        ..wire::WorldLocNotification::default()
    }
    .to_raw()
}

/// A gateway request's gateway and depth: `(int64, int)` or `(int64)`. `None` in another layout.
#[must_use]
pub fn gateway_params(params: &[Param]) -> Option<(u64, Option<i64>)> {
    let gateway = match params.first()? {
        Param::Int64(id) | Param::Int(id) => u64::try_from(*id).ok()?,
        Param::Uint(id) => *id,
        _ => return None,
    };
    let depth = match params.get(1) {
        None => None,
        Some(Param::Int(depth) | Param::Int64(depth)) => Some(*depth),
        Some(Param::Uint(depth)) => i64::try_from(*depth).ok(),
        Some(_) => return None,
    };
    (params.len() <= 2).then_some((gateway, depth))
}

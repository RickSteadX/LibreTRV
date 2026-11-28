//! Map streaming as decisions: which map columns each player of a world made of them holds, which
//! go to it next as it moves, and which go to it again after a protection switch.
//!
//! A world of map columns that keeps column views ([`crate::InstanceConfig::column_views`]) keeps a
//! view for each player receiving them ([`crate::PlayerSeed::columns`]).
//! [`crate::Registry::columns_due`] names the columns within the radius around the player's column
//! it does not hold, nearest first, within the budget the caller gives (OBSERVED, the hub capture:
//! a circle of 12 columns, docs/research/protocol-map/world.md section 2.4). A protection switch
//! queues every held column again ([`crate::Registry::resend_due`]); the client asks for a column
//! it lacks while it holds the four beside it (`WORLD_COLUMN_REQUEST`, FACT). The caller keeps the
//! flow control, and a budget of 0 sends nothing. Without streaming a player counts as holding
//! every column ([`crate::Instance::has_column`]).
//!
//! # The client's draw distance
//!
//! The client reports its draw distance at every world entry and on every change (`0x0E7F02AC`
//! f0, FACT: FUN_140442150, FUN_1403d10f0; [`crate::Registry::set_draw_distance`]). It drops a
//! column once the column's origin lies farther than `int(1.15·max(drawDistance, 96)²)` blocks
//! squared from the origin of the player's column, with no count, memory or time cap (FACT:
//! FUN_140526310; [`drop_limit`]). Once it reported:
//!
//! - columns go to it within the smaller of the world's radius and its draw distance, at least 96
//!   blocks ([`DROP_FLOOR`]);
//! - a held column is forgotten only once the client may have dropped it: from any column it may
//!   stand in, `FORGET_MARGIN` blocks each way around where trvd last saw it, the column lies past
//!   its drop distance. The client keeps the columns just past the radius anyway, so walking back
//!   sends them no second time; and trvd never counts as held a column the client dropped while
//!   it moved less than the margin past its last reported position;
//! - a column the margin would forget at once is not sent until the player stands clear of the
//!   column's edge.
//!
//! Before a report, the radius is the world's and a column is forgotten as it leaves the circle
//! ([`within_reach`]).

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};

use libretrv_store::Aabb;

use crate::columns::{COLUMN_EDGE, column_origin};
use crate::events::{EntityId, SessionId};

/// How far around a player map streaming sends columns by default, in blocks: 192, the official
/// hub's circle of 12 columns (OBSERVED, docs/research/protocol-map/world.md section 2.4).
pub const STREAM_RADIUS: u32 = 192;

/// The largest streaming radius a world takes, in blocks ([`crate::InstanceConfig::validate`]);
/// ours, far past trvd's own limit of 512.
pub const MAX_STREAM_RADIUS: u32 = 4096;

/// Most entries a world keeps recorded for players who have not joined yet; the oldest goes first
/// (ours: a player joins within seconds of its entry, and trvd serves 2 to 10).
pub const MAX_PENDING_ENTRIES: usize = 64;

/// The draw distance below which the client drops columns as at this one, in blocks (FACT:
/// FUN_140526310 takes `max(drawDistance, 96)`); also the smallest radius a reported draw
/// distance streams (module docs).
pub const DROP_FLOOR: u32 = 96;

/// How far the client may stand from where trvd last saw it, in blocks along each axis, when trvd
/// works out which columns it may have dropped (module docs; ours). A model of walks at 8 to 40
/// blocks a second, positions every 0.17 s arriving 0.15 s late, left no hole the client could
/// see with 8 blocks, where 4 left some past 25 blocks a second and the old rule (forget at the
/// circle) left some on sharp turns.
pub const FORGET_MARGIN: i32 = 8;

/// The client's drop distance squared for the draw distance `draw`, in blocks squared:
/// `int(1.15·max(draw, 96)²)` (FACT, FUN_140526310). A column whose origin lies farther than
/// this from the origin of the player's column is dropped.
pub fn drop_limit(draw: u32) -> i64 {
    let reach = i64::from(draw.clamp(DROP_FLOOR, MAX_STREAM_RADIUS));
    reach * reach * 115 / 100
}

/// What map streaming does in a world ([`crate::InstanceConfig::stream`]; trvd:
/// `world.map_stream` and `world.map_stream_radius`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamSettings {
    /// Columns within this many blocks of a player are sent to it ([`within_reach`]), or within
    /// its draw distance when that is smaller (module docs).
    pub radius: u32,
}

impl Default for StreamSettings {
    fn default() -> Self {
        Self {
            radius: STREAM_RADIUS,
        }
    }
}

/// The radius in whole columns: `radius` blocks over 16.
fn reach_of(radius: u32) -> i64 {
    i64::from(radius) / i64::from(COLUMN_EDGE)
}

/// Whether the column at `origin` lies within `radius` blocks of the column at `here` (module
/// docs): its offset from `here` in whole columns, `(dx, dz)`, has `dx² + dz²` at most the radius
/// in columns squared, the official circle.
pub fn within_reach(here: [i32; 2], origin: [i32; 2], radius: u32) -> bool {
    let edge = i64::from(COLUMN_EDGE);
    let dx = (i64::from(origin[0]) - i64::from(here[0])).div_euclid(edge);
    let dz = (i64::from(origin[1]) - i64::from(here[1])).div_euclid(edge);
    let reach = reach_of(radius);
    dx * dx + dz * dz <= reach * reach
}

/// The column offsets (in columns) within `radius` blocks ([`within_reach`]), nearest first: by
/// straight-line distance, then x and z.
pub fn stream_offsets(radius: u32) -> Vec<[i32; 2]> {
    let reach = i32::try_from(reach_of(radius)).unwrap_or(i32::MAX);
    let square = |dx: i32, dz: i32| i64::from(dx).pow(2) + i64::from(dz).pow(2);
    let mut offsets: Vec<[i32; 2]> = (-reach..=reach)
        .flat_map(|dx| (-reach..=reach).map(move |dz| [dx, dz]))
        .filter(|&[dx, dz]| square(dx, dz) <= i64::from(reach).pow(2))
        .collect();
    offsets.sort_by_key(|&[dx, dz]| (square(dx, dz), dx, dz));
    offsets
}

/// Chebyshev distance in blocks between two column origins.
pub fn column_distance(a: [i32; 2], b: [i32; 2]) -> u64 {
    let dx = (i64::from(a[0]) - i64::from(b[0])).unsigned_abs();
    let dz = (i64::from(a[1]) - i64::from(b[1])).unsigned_abs();
    dx.max(dz)
}

/// Where a player stands as streaming sees it: its column, and the columns it may stand in, the
/// corners of those within [`FORGET_MARGIN`] of where trvd last saw it (its column alone before
/// its client reported a draw distance).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Spot {
    here: [i32; 2],
    low: [i32; 2],
    high: [i32; 2],
}

impl Spot {
    /// The spot of a player in the block column `at` (x and z), with `margin` blocks each way.
    fn new(at: [i32; 2], margin: i32) -> Self {
        let [x, z] = at;
        Self {
            here: column_origin(x, z),
            low: column_origin(x.saturating_sub(margin), z.saturating_sub(margin)),
            high: column_origin(x.saturating_add(margin), z.saturating_add(margin)),
        }
    }

    /// The square of the farthest distance in blocks from the columns the player may stand in to
    /// the column at `origin`, origin to origin.
    fn farthest(&self, origin: [i32; 2]) -> i64 {
        let far = |at: i32, low: i32, high: i32| {
            let (a, b) = (
                i64::from(at) - i64::from(low),
                i64::from(at) - i64::from(high),
            );
            (a * a).max(b * b)
        };
        far(origin[0], self.low[0], self.high[0]) + far(origin[1], self.low[1], self.high[1])
    }
}

/// The map columns one player holds (module docs).
#[derive(Debug, Default)]
struct ColumnView {
    /// The columns it holds, by origin: the entry's from its entry on, and with streaming those
    /// streamed to it since, less those forgotten.
    held: HashSet<[i32; 2]>,
    /// With streaming, where it stood when every column due had been sent: nothing is due until
    /// it stands elsewhere.
    settled: Option<Spot>,
    /// Where it stood when the held columns were last forgotten.
    forgot: Option<Spot>,
    /// The draw distance its client reported, in blocks (module docs).
    draw: Option<u32>,
    /// The columns it holds that go to it again in the variant in force, after a protection
    /// switch: the farthest first, so the nearest pops first.
    resend: Vec<[i32; 2]>,
}

impl ColumnView {
    /// The spot of a player in the block column `at`: with the margin once its client reported
    /// a draw distance.
    fn spot(&self, at: [i32; 2]) -> Spot {
        Spot::new(
            at,
            if self.draw.is_some() {
                FORGET_MARGIN
            } else {
                0
            },
        )
    }

    /// The streaming radius for this player in a world streaming `stream` (module docs).
    fn radius(&self, stream: StreamSettings) -> u32 {
        self.draw.map_or(stream.radius, |draw| {
            stream.radius.min(draw.max(DROP_FLOOR))
        })
    }

    /// Whether the player at `spot` still holds the column at `origin` it was sent, in a world
    /// streaming `stream` (module docs).
    fn keeps(&self, spot: &Spot, origin: [i32; 2], stream: StreamSettings) -> bool {
        match self.draw {
            Some(draw) => spot.farthest(origin) <= drop_limit(draw),
            None => within_reach(spot.here, origin, stream.radius),
        }
    }
}

/// The column views of one world (module docs): one per player that receives map columns, and
/// the entries sent to players who have not joined yet.
#[derive(Debug, Default)]
pub(crate) struct ColumnViews {
    /// Map streaming, when on.
    stream: Option<StreamSettings>,
    /// [`stream_offsets`] of the streaming radius.
    offsets: Vec<[i32; 2]>,
    views: HashMap<SessionId, ColumnView>,
    /// The variant each entry went out in (whether open), by the entity id of its player, until
    /// the player joins.
    entries: BTreeMap<EntityId, bool>,
    /// The draw distance each client reported before its player joined, by the entity id of its
    /// player.
    draws: BTreeMap<EntityId, u32>,
}

impl ColumnViews {
    /// No views yet, streaming as `stream` says.
    pub(crate) fn new(stream: Option<StreamSettings>) -> Self {
        Self {
            stream,
            offsets: stream.map_or_else(Vec::new, |stream| stream_offsets(stream.radius)),
            ..Self::default()
        }
    }

    /// Whether columns are streamed past the entry's.
    pub(crate) fn streams(&self) -> bool {
        self.stream.is_some()
    }

    /// A view for the player of `session`, whose entity is `entity`, holding the entry's columns
    /// `entry`. Returns the variant its entry went out in (whether open), when one was recorded
    /// for it ([`ColumnViews::record`]).
    pub(crate) fn open(
        &mut self,
        session: SessionId,
        entity: EntityId,
        entry: &[[i32; 2]],
    ) -> Option<bool> {
        let sent = self.entries.remove(&entity);
        self.views.insert(
            session,
            ColumnView {
                held: entry.iter().copied().collect(),
                draw: self.draws.remove(&entity),
                ..ColumnView::default()
            },
        );
        sent
    }

    /// The player of `session` left: its view goes.
    pub(crate) fn close(&mut self, session: SessionId) {
        self.views.remove(&session);
    }

    /// Whether the player of `session` has a view.
    pub(crate) fn has_view(&self, session: SessionId) -> bool {
        self.views.contains_key(&session)
    }

    /// The columns the player of `session` holds, where columns stream and it has a view.
    pub(crate) fn held(&self, session: SessionId) -> Vec<[i32; 2]> {
        let view = self.views.get(&session).filter(|_| self.stream.is_some());
        view.map_or_else(Vec::new, |view| view.held.iter().copied().collect())
    }

    /// Whether columns may still be due to the player of `session`: it has a view in a world that
    /// streams, and the last call of [`ColumnViews::columns_due_ready`] did not find every column
    /// due sent where it stood (it left some unmade or past its budget, or had no budget and saw
    /// the player somewhere new). Before the first call, which streaming starts with, none waits.
    pub(crate) fn waits(&self, session: SessionId) -> bool {
        let view = self.views.get(&session).filter(|_| self.stream.is_some());
        view.is_some_and(|view| view.forgot.is_some() && view.settled != view.forgot)
    }

    /// Whether the player of `session` holds the column at `origin`: always without streaming,
    /// and for a player without a view.
    pub(crate) fn holds(&self, session: SessionId, origin: [i32; 2]) -> bool {
        self.stream.is_none()
            || self
                .views
                .get(&session)
                .is_none_or(|view| view.held.contains(&origin))
    }

    /// Records that the entry's columns went to the player of `entity` in the variant `open`, for
    /// its join. A player who joined already is not recorded: its view holds the entry's columns
    /// from the join on. Past [`MAX_PENDING_ENTRIES`] the oldest record goes (entity ids grow).
    pub(crate) fn record(&mut self, entity: EntityId, open: bool) {
        self.entries.insert(entity, open);
        while self.entries.len() > MAX_PENDING_ENTRIES {
            self.entries.pop_first();
        }
    }

    /// The client of the player of `session` reported the draw distance `draw`, in blocks
    /// (module docs): streaming takes it from the next call on. Returns whether the player has a
    /// view.
    pub(crate) fn set_draw(&mut self, session: SessionId, draw: u32) -> bool {
        let Some(view) = self.views.get_mut(&session) else {
            return false;
        };
        if view.draw != Some(draw) {
            view.draw = Some(draw);
            view.settled = None;
            view.forgot = None;
        }
        true
    }

    /// The client of `entity`'s player reported the draw distance `draw` before its join: its
    /// view takes it ([`ColumnViews::open`]). Past [`MAX_PENDING_ENTRIES`] the oldest goes.
    pub(crate) fn record_draw(&mut self, entity: EntityId, draw: u32) {
        self.draws.insert(entity, draw);
        while self.draws.len() > MAX_PENDING_ENTRIES {
            self.draws.pop_first();
        }
    }

    /// Queues every column the player of `session` holds to go to it again, the nearest to its
    /// column `here` first, in place of what was queued. Returns whether it has a view.
    pub(crate) fn queue_resend(&mut self, session: SessionId, here: [i32; 2]) -> bool {
        let Some(view) = self.views.get_mut(&session) else {
            return false;
        };
        let mut held: Vec<[i32; 2]> = view.held.iter().copied().collect();
        held.sort_unstable_by_key(|&origin| Reverse((column_distance(origin, here), origin)));
        view.resend = held;
        true
    }

    /// The player of `session` lacks the column at `origin` (a request): one it holds
    /// goes to the end of its re-send queue, which pops first. Returns whether it was queued: not
    /// for a column it does not hold, nor without a view.
    pub(crate) fn request(&mut self, session: SessionId, origin: [i32; 2]) -> bool {
        let Some(view) = self.views.get_mut(&session) else {
            return false;
        };
        if !view.held.contains(&origin) {
            return false;
        }
        view.resend.retain(|&queued| queued != origin);
        view.resend.push(origin);
        true
    }

    /// The next columns of the re-send queue of `session`'s player, at most `budget`, nearest
    /// first; those it no longer holds are dropped from the queue on the way.
    pub(crate) fn resend_due(&mut self, session: SessionId, budget: usize) -> Vec<[i32; 2]> {
        let Some(view) = self.views.get_mut(&session) else {
            return Vec::new();
        };
        let mut due = Vec::new();
        while due.len() < budget {
            let Some(origin) = view.resend.pop() else {
                break;
            };
            if view.held.contains(&origin) {
                due.push(origin);
            }
        }
        due
    }

    /// What streaming sends the player of `session` standing in the block column `at` (x and z)
    /// within `bounds`, at most `budget` columns (module docs): first the held columns it may
    /// have dropped are forgotten, then those due that `ready` passes go, nearest first; the
    /// first [`WARM_AHEAD`] it does not pass go to `missing` ([`crate::ColumnTerrain::warm`]).
    pub(crate) fn columns_due_ready(
        &mut self,
        session: SessionId,
        at: [i32; 2],
        bounds: &Aabb,
        budget: usize,
        ready: &mut dyn FnMut([i32; 2]) -> bool,
        missing: &mut Vec<[i32; 2]>,
    ) -> Vec<[i32; 2]> {
        let (Some(stream), Some(view)) = (self.stream, self.views.get_mut(&session)) else {
            return Vec::new();
        };
        let spot = view.spot(at);
        if view.forgot != Some(spot) {
            let mut held = std::mem::take(&mut view.held);
            held.retain(|&origin| view.keeps(&spot, origin, stream));
            view.held = held;
            view.forgot = Some(spot);
        }
        // No budget (the player's connection has no room, or the caller paces): nothing goes.
        if budget == 0 || view.settled == Some(spot) {
            return Vec::new();
        }
        let reach = reach_of(view.radius(stream));
        let square = |[dx, dz]: [i32; 2]| i64::from(dx).pow(2) + i64::from(dz).pow(2);
        let circle = self
            .offsets
            .partition_point(|&offset| square(offset) <= reach * reach);
        let (min, max) = (bounds.min(), bounds.max());
        // Columns wholly outside the world's bounds stay unsent.
        let inside = |at: i32, low: i32, high: i32| {
            at <= high && at.checked_add(COLUMN_EDGE - 1).is_none_or(|end| end >= low)
        };
        let [hx, hz] = spot.here;
        let mut due = Vec::new();
        let mut left = false;
        for &[dx, dz] in &self.offsets[..circle] {
            let Some(origin) = dx
                .checked_mul(COLUMN_EDGE)
                .and_then(|dx| hx.checked_add(dx))
                .zip(
                    dz.checked_mul(COLUMN_EDGE)
                        .and_then(|dz| hz.checked_add(dz)),
                )
                .map(|(x, z)| [x, z])
            else {
                continue;
            };
            if !inside(origin[0], min[0], max[0]) || !inside(origin[1], min[2], max[2]) {
                continue;
            }
            // Held, or one the margin would forget at once.
            if view.held.contains(&origin) || !view.keeps(&spot, origin, stream) {
                continue;
            }
            if due.len() == budget {
                left = true;
                break;
            }
            if !ready(origin) {
                left = true;
                if missing.len() < budget * WARM_AHEAD {
                    missing.push(origin);
                }
                continue;
            }
            view.held.insert(origin);
            due.push(origin);
        }
        view.settled = (!left).then_some(spot);
        due
    }
}

/// How many budgets of columns not yet made one call of [`ColumnViews::columns_due_ready`] has made
/// ahead, nearest first (ours).
const WARM_AHEAD: usize = 4;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offsets_fill_the_circle_nearest_first() {
        let offsets = stream_offsets(192);
        // The integer points within 12 of the origin (Gauss's circle count for 12).
        assert_eq!(offsets.len(), 441);
        assert_eq!(offsets[0], [0, 0]);
        let square = |[dx, dz]: [i32; 2]| dx * dx + dz * dz;
        assert!(offsets.windows(2).all(|w| square(w[0]) <= square(w[1])));
        assert!(offsets.iter().all(|&o| square(o) <= 144));
        assert!(offsets.contains(&[12, 0]) && !offsets.contains(&[9, 8]));
        // The sides before the corners.
        assert_eq!(&offsets[1..5], [[-1, 0], [0, -1], [0, 1], [1, 0]]);
        assert_eq!(stream_offsets(15), [[0, 0]]);
        assert_eq!(column_distance([-16, 32], [48, 0]), 64);
        assert_eq!(
            column_distance([i32::MIN, 0], [i32::MAX, 0]),
            u64::from(u32::MAX)
        );
    }

    #[test]
    fn the_reach_is_a_circle_of_whole_columns() {
        let here = [-16, 32];
        assert!(within_reach(here, here, 0));
        assert!(within_reach(here, [-16 + 192, 32], 192));
        assert!(!within_reach(here, [-16 + 208, 32], 192));
        // 9 and 8 columns away: 145 is past 12 squared, 8 and 8 (128) is not.
        assert!(!within_reach(here, [-16 + 144, 32 + 128], 192));
        assert!(within_reach(here, [-16 - 128, 32 - 128], 192));
        // A radius short of a whole column reaches the column itself only.
        assert!(!within_reach(here, [0, 32], 15));
        // The far ends of the grid, without overflow.
        assert!(within_reach([i32::MIN, 0], [i32::MAX - 15, 0], u32::MAX));
        assert!(!within_reach([i32::MIN, 0], [i32::MAX - 15, 0], 4096));
    }

    #[test]
    fn the_drop_limit_is_the_client_s() {
        // At the default 192 the client keeps dx² + dz² up to 165 columns squared.
        assert_eq!(drop_limit(192), 42_393);
        assert!(165 * 256 <= drop_limit(192) && 166 * 256 > drop_limit(192));
        assert_eq!(drop_limit(32), drop_limit(96));
        // Whether the client multiplies in floats or not, it drops the same columns at every
        // draw distance it allows (32 to 210): only sums of two squares are column distances.
        let sums: Vec<i64> = (0..16i64)
            .flat_map(|dx| (0..16i64).map(move |dz| dx * dx + dz * dz))
            .collect();
        for draw in 32..=210u32 {
            let reach = draw.max(DROP_FLOOR) as f32;
            let floats = [1.15f32 * (reach * reach), 1.15f32 * reach * reach].map(|v| v as i64);
            for float in floats {
                for &sum in &sums {
                    let dropped = |limit: i64| sum * 256 > limit;
                    assert_eq!(dropped(float), dropped(drop_limit(draw)), "{draw} {sum}");
                }
            }
        }
    }

    #[test]
    fn pending_entries_are_bounded_oldest_first() {
        let mut views = ColumnViews::new(None);
        for n in 0..(MAX_PENDING_ENTRIES as u64 + 3) {
            views.record(EntityId(100 + n), n % 2 == 0);
        }
        assert_eq!(views.entries.len(), MAX_PENDING_ENTRIES);
        assert!(!views.entries.contains_key(&EntityId(102)));
        assert_eq!(
            views.entries.first_key_value(),
            Some((&EntityId(103), &false))
        );
        // A join takes its record.
        assert_eq!(views.open(SessionId(1), EntityId(104), &[]), Some(true));
        assert_eq!(views.open(SessionId(2), EntityId(1), &[]), None);
        assert_eq!(views.entries.len(), MAX_PENDING_ENTRIES - 1);
    }

    #[test]
    fn a_view_waits_until_a_call_sent_every_column_due_where_it_stands() {
        let mut views = ColumnViews::new(Some(StreamSettings { radius: 32 }));
        let bounds = Aabb::from_corners([-1_024, 0, -1_024], [1_023, 255, 1_023]);
        let me = SessionId(1);
        assert!(!views.waits(me));
        views.open(me, EntityId(7), &[]);
        assert!(!views.waits(me), "streaming starts with the first call");
        let mut missing = Vec::new();
        let mut call = |views: &mut ColumnViews, at, budget, ready: &dyn Fn([i32; 2]) -> bool| {
            let mut ready = |origin| ready(origin);
            (views.columns_due_ready(me, at, &bounds, budget, &mut ready, &mut missing)).len()
        };
        // The pool has not made the column east of it yet: that one waits, with no move to come.
        let unmade = |origin| origin != [16, 0];
        assert_eq!(call(&mut views, [0, 0], 16, &unmade), 12);
        assert!(views.waits(me));
        assert_eq!(call(&mut views, [0, 0], 16, &|_| true), 1);
        assert!(!views.waits(me));
        // A move out of turn sends nothing: its new ring waits; past a budget, the rest does.
        assert_eq!(call(&mut views, [16, 0], 0, &|_| true), 0);
        assert!(views.waits(me));
        assert_eq!(call(&mut views, [16, 0], 1, &|_| true), 1);
        assert!(views.waits(me));
        assert_eq!(call(&mut views, [16, 0], 16, &|_| true), 4);
        assert!(!views.waits(me));
    }
}

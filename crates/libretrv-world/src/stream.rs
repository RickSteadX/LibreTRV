//! Map streaming as decisions: which map columns each player of a world made of them holds, which
//! go to it next as it moves, and which go to it again after a protection switch.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};

use libretrv_store::Aabb;

use crate::columns::{COLUMN_EDGE, column_origin};
use crate::events::{EntityId, SessionId};

/// How far around a player map streaming sends columns by default, in blocks: 192, the official
/// hub's circle of 12 columns.
pub const STREAM_RADIUS: u32 = 192;

/// The largest streaming radius a world takes, in blocks ([`crate::InstanceConfig::validate`]);
/// far past trvd's own limit of 512.
pub const MAX_STREAM_RADIUS: u32 = 4096;

/// Most entries a world keeps recorded for players who have not joined yet; the oldest goes first
/// (a player joins within seconds of its entry, and trvd serves 2 to 10).
pub const MAX_PENDING_ENTRIES: usize = 64;

/// The draw distance below which the client drops columns as at this one, in blocks
/// (FUN_140526310 takes `max(drawDistance, 96)`); also the smallest radius a reported draw
/// distance streams.
pub const DROP_FLOOR: u32 = 96;

/// How far the client may stand from where trvd last saw it, in blocks along each axis, when trvd
/// works out which columns it may have dropped.
pub const FORGET_MARGIN: i32 = 8;

/// The client's drop distance squared for the draw distance `draw`, in blocks squared:
/// `int(1.15 * max(draw, 96)^2)` (FUN_140526310). A column whose origin lies farther than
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
    /// its draw distance when that is smaller.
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
/// docs): its offset from `here` in whole columns, `(dx, dz)`, has `dx^2 + dz^2` at most the radius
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

/// The column offsets within `radius` blocks ([`within_reach`]) in the official server's order: a
/// square spiral, ring by ring outward. A geode cave's entry lists its columns so; the stream goes
/// by the player's [`Heading`].
pub fn spiral_offsets(radius: u32) -> Vec<[i32; 2]> {
    let reach = i32::try_from(reach_of(radius)).unwrap_or(i32::MAX);
    let square = |[dx, dz]: [i32; 2]| i64::from(dx).pow(2) + i64::from(dz).pow(2);
    let mut offsets = vec![[0, 0]];
    for k in 1..=reach {
        offsets.extend((0..=k).map(|x| [x, k]));
        offsets.extend((-k..k).rev().map(|z| [k, z]));
        offsets.extend((-k..k).rev().map(|x| [x, -k]));
        offsets.extend((-k + 1..=k).map(|z| [-k, z]));
        offsets.extend((-k + 1..0).map(|x| [x, k]));
    }
    offsets.retain(|&offset| square(offset) <= i64::from(reach).pow(2));
    offsets
}

/// The most map columns a teleport sends at once ([`crate::Registry::teleport_burst`]): 90, the
/// official bursts' (89, 90 and 90 at the tutorial's jumps). The official server stopped
/// at about 240 KiB of columns; trvd counts columns.
pub const TELEPORT_BURST: usize = 90;

/// How near a player, in columns, those due go before all others, the nearest first: the ground it
/// stands on and turns round on.
const CLOSE: f64 = 3.0;

/// How much a [`Heading`] draws the columns ahead forward. One straight ahead goes with those a
/// fifth as far to the side, and before those a ninth as far behind. After an entry a quarter of
/// the circle ahead is then complete a third of the way through the columns due.
const LEAD: f64 = 0.8;

/// The slowest a player goes along the ground, in blocks per second, for its way to count.
const GOING: f64 = 1.0;

/// Which way a player looks and which way it goes: the columns that way are streamed first.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Heading {
    /// The unit vector along x and z it looks along.
    look: Option<[f64; 2]>,
    /// The one it moves along, while it moves.
    going: Option<[f64; 2]>,
}

impl Heading {
    /// The heading of a player who looks along `yaw` (0 faces +z, growing towards +x) and moves at
    /// `velocity`, in blocks per second.
    pub fn new(yaw: f32, velocity: [f32; 3]) -> Self {
        let [x, _, z] = velocity.map(f64::from);
        let speed = x.hypot(z);
        Self {
            going: (speed.is_finite() && speed >= GOING).then(|| [x / speed, z / speed]),
            ..Self::looking(yaw)
        }
    }

    /// The heading of a player who looks along `yaw` and stands.
    pub fn looking(yaw: f32) -> Self {
        let (sin, cos) = f64::from(yaw).sin_cos();
        Self {
            look: yaw.is_finite().then_some([sin, cos]),
            going: None,
        }
    }

    /// The place of the column `offset` columns from the player's among those due, the lowest
    /// first. Past [`CLOSE`] it is the column's distance less [`LEAD`] of how far it lies ahead,
    /// along the look or the way, whichever is more.
    fn rank(self, offset: [i32; 2]) -> f64 {
        let [x, z] = offset.map(f64::from);
        let away = x.hypot(z);
        if away <= CLOSE {
            // Under every other's, which are 0 at least.
            return away - 2.0 * CLOSE;
        }
        let ahead = (self.look.into_iter().chain(self.going))
            .map(|[hx, hz]| x * hx + z * hz)
            .reduce(f64::max);
        away - LEAD * ahead.unwrap_or(0.0)
    }
}

/// How many positions away from a teleport's destination keep its columns held:
/// those the client sent before it took the `TeleportTo`, at most one or two at its five a
/// second.
pub const STALE_PASSES: u8 = 3;

/// How near a teleport's destination, in blocks along each axis, a reported position counts as
/// the player arrived: two columns, room for a fall or a step.
const ARRIVAL_SLACK: u64 = 2 * COLUMN_EDGE as u64;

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

/// The map columns one player holds.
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
    /// The draw distance its client reported, in blocks.
    draw: Option<u32>,
    /// The columns it holds that go to it again in the variant in force, after a protection
    /// switch: the farthest first, so the nearest pops first.
    resend: Vec<[i32; 2]>,
    /// Where a teleport sent it, until it is reported there ("Teleports").
    arrival: Option<Arrival>,
}

/// Where a teleport sent a player ([`ColumnViews::teleport_burst`]).
#[derive(Debug, Clone, Copy)]
struct Arrival {
    spot: Spot,
    /// The forgetting passes made since at positions away from it.
    passes: u8,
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

    /// The streaming radius for this player in a world streaming `stream`.
    fn radius(&self, stream: StreamSettings) -> u32 {
        self.draw.map_or(stream.radius, |draw| {
            stream.radius.min(draw.max(DROP_FLOOR))
        })
    }

    /// Whether the player at `spot` still holds the column at `origin` it was sent, in a world
    /// streaming `stream`.
    fn keeps(&self, spot: &Spot, origin: [i32; 2], stream: StreamSettings) -> bool {
        match self.draw {
            Some(draw) => spot.farthest(origin) <= drop_limit(draw),
            None => within_reach(spot.here, origin, stream.radius),
        }
    }

    /// The columns due to the player at `spot`, those its `heading` puts first at the front, in a
    /// world streaming `stream` within `bounds`: those of `offsets` ([`stream_offsets`]) within its
    /// radius that it does not hold, less those the margin would forget at once.
    fn lacking(
        &self,
        offsets: &[[i32; 2]],
        spot: &Spot,
        heading: Heading,
        bounds: &Aabb,
        stream: StreamSettings,
    ) -> Vec<[i32; 2]> {
        let reach = reach_of(self.radius(stream));
        let square = |[dx, dz]: [i32; 2]| i64::from(dx).pow(2) + i64::from(dz).pow(2);
        let circle = offsets.partition_point(|&offset| square(offset) <= reach * reach);
        let mut lacking: Vec<(f64, [i32; 2])> = (offsets[..circle].iter())
            .filter_map(|&offset| {
                let origin = origin_in(spot.here, offset, bounds)?;
                let due = !self.held.contains(&origin) && self.keeps(spot, origin, stream);
                due.then(|| (heading.rank(offset), origin))
            })
            .collect();
        // A stable sort: the nearer of two alike goes first.
        lacking.sort_by(|a, b| a.0.total_cmp(&b.0));
        lacking.into_iter().map(|(_, origin)| origin).collect()
    }
}

/// The column views of one world: one per player that receives map columns, and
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

    /// Whether columns may still be due to the player of `session`. It has a view in a world that
    /// streams, and the last call of [`ColumnViews::columns_due_ready`] did not find every column
    /// due sent where it stood. That call left some unmade or past its budget, or had no budget
    /// and saw the player somewhere new. Before the first call, which streaming starts with, none
    /// waits.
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

    /// The client of the player of `session` reported the draw distance `draw`, in blocks:
    /// streaming takes it from the next call on. Returns whether the player has a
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

    /// The draw distance the client of the player of `session` last reported, in blocks.
    pub(crate) fn draw(&self, session: SessionId) -> Option<u32> {
        self.views.get(&session)?.draw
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

    /// The player of `session` was sent the columns at `origins` out of the stream (a terraform's
    /// area, `crate::terraform`): it holds them. Returns whether it has a view.
    pub(crate) fn hold(&mut self, session: SessionId, origins: &[[i32; 2]]) -> bool {
        let Some(view) = self.views.get_mut(&session) else {
            return false;
        };
        view.held.extend(origins);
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
    /// within `bounds`, at most `budget` columns. First the held columns it may have dropped
    /// are forgotten. Then those due that `ready` passes go, by its `heading`. Of those next in
    /// turn, the ones `ready` does not pass go to `missing`, at most [`WARM`]
    /// ([`crate::ColumnTerrain::warm`]). They do so without a budget too: while the player's pacing
    /// holds the stream back, the pool makes what goes next.
    #[expect(clippy::too_many_arguments, reason = "one caller, a call's own facts")]
    pub(crate) fn columns_due_ready(
        &mut self,
        session: SessionId,
        at: [i32; 2],
        heading: Heading,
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
            // A position away from a teleport's destination, sent before the client took it,
            // forgets nothing there.
            let away = |arrival: &Arrival| {
                column_distance(arrival.spot.here, spot.here) > ARRIVAL_SLACK
                    && arrival.passes < STALE_PASSES
            };
            view.arrival = (view.arrival.filter(away)).map(|arrival| Arrival {
                passes: arrival.passes + 1,
                ..arrival
            });
            let mut held = std::mem::take(&mut view.held);
            held.retain(|&origin| {
                view.keeps(&spot, origin, stream)
                    || (view.arrival)
                        .is_some_and(|arrival| view.keeps(&arrival.spot, origin, stream))
            });
            view.held = held;
            view.forgot = Some(spot);
        }
        if view.settled == Some(spot) {
            return Vec::new();
        }
        let mut due = Vec::new();
        let (mut left, mut next) = (false, 0);
        for origin in view.lacking(&self.offsets, &spot, heading, bounds, stream) {
            let goes = due.len() < budget;
            if !goes {
                left = true;
                next += 1;
                if next > WARM {
                    break;
                }
            }
            if !ready(origin) {
                left = true;
                if missing.len() < WARM {
                    missing.push(origin);
                }
            } else if goes {
                view.held.insert(origin);
                due.push(origin);
            }
        }
        view.settled = (!left).then_some(spot);
        due
    }

    /// What a teleport of the player of `session` to the block column `to` (x and z) sends at once
    /// ("Teleports"). Of the first `budget` columns around its column within its radius and
    /// `bounds` that it does not hold, by its `heading`, those `ready` passes go. The others go to
    /// `missing`, for the stream.
    #[expect(clippy::too_many_arguments, reason = "one caller, a call's own facts")]
    pub(crate) fn teleport_burst(
        &mut self,
        session: SessionId,
        to: [i32; 2],
        heading: Heading,
        bounds: &Aabb,
        budget: usize,
        ready: &mut dyn FnMut([i32; 2]) -> bool,
        missing: &mut Vec<[i32; 2]>,
    ) -> Vec<[i32; 2]> {
        let (Some(stream), Some(view)) = (self.stream, self.views.get_mut(&session)) else {
            return Vec::new();
        };
        let spot = view.spot(to);
        view.arrival = Some(Arrival { spot, passes: 0 });
        let lacking = view.lacking(&self.offsets, &spot, heading, bounds, stream);
        let mut due = Vec::new();
        for origin in lacking.into_iter().take(budget) {
            if ready(origin) {
                due.push(origin);
            } else {
                missing.push(origin);
            }
        }
        view.held.extend(&due);
        due
    }
}

/// The origin of the column `offset` columns from the column at `here`, when it lies within
/// `bounds`: a column wholly outside the world's bounds stays unsent.
fn origin_in(here: [i32; 2], offset: [i32; 2], bounds: &Aabb) -> Option<[i32; 2]> {
    let along = |at: i32, by: i32| {
        by.checked_mul(COLUMN_EDGE)
            .and_then(|by| at.checked_add(by))
    };
    let origin = [along(here[0], offset[0])?, along(here[1], offset[1])?];
    let (min, max) = (bounds.min(), bounds.max());
    let inside = |at: i32, low: i32, high: i32| {
        at <= high && at.checked_add(COLUMN_EDGE - 1).is_none_or(|end| end >= low)
    };
    (inside(origin[0], min[0], max[0]) && inside(origin[1], min[2], max[2])).then_some(origin)
}

/// The most columns not yet made that one call of [`ColumnViews::columns_due_ready`] has made ahead:
/// some three batches of the stream's.
const WARM: usize = 100;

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
    fn reach_is_column_circle() {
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
    fn drop_limit_matches_client() {
        // At the default 192 the client keeps dx^2 + dz^2 up to 165 columns squared.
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
    fn spiral_starts_at_plus_z() {
        let spiral = stream_offsets(192).len();
        let offsets = spiral_offsets(192);
        assert_eq!(offsets.len(), spiral, "the same circle");
        assert_eq!(
            offsets[..9],
            [
                [0, 0],
                [0, 1],
                [1, 1],
                [1, 0],
                [1, -1],
                [0, -1],
                [-1, -1],
                [-1, 0],
                [-1, 1]
            ]
        );
        // The official entry manifest: the first 64 cells, the 7 by 7 square and 15 cells of
        // ring 4, (0..4, 4), (4, 3..-4), (3, -4) and (2, -4).
        let ring = |[dx, dz]: [i32; 2]| dx.abs().max(dz.abs());
        assert!(offsets[..49].iter().all(|&o| ring(o) <= 3));
        let mut ring4: Vec<[i32; 2]> = (0..=4).map(|x| [x, 4]).collect();
        ring4.extend((-4..4).rev().map(|z| [4, z]));
        ring4.extend([[3, -4], [2, -4]]);
        assert_eq!(offsets[49..64], ring4[..]);
        // Ring by ring; corners past the circle left out.
        assert!(offsets.windows(2).all(|w| ring(w[0]) <= ring(w[1])));
        assert!(!offsets.contains(&[9, 9]) && offsets.contains(&[0, 12]));
    }

    #[test]
    fn teleport_burst_outlasts_stale() {
        let mut views = ColumnViews::new(Some(StreamSettings { radius: 192 }));
        let bounds = Aabb::from_corners([-8_192, 0, -8_192], [8_191, 255, 8_191]);
        let me = SessionId(1);
        views.open(me, EntityId(7), &[]);
        let mut missing = Vec::new();
        let due = |views: &mut ColumnViews, at| {
            let mut ready = |_| true;
            let heading = Heading::default();
            views.columns_due_ready(me, at, heading, &bounds, 0, &mut ready, &mut Vec::new())
        };
        due(&mut views, [8, 8]);
        // Far out: the first columns around the destination's, its own first, the column (0, 16)
        // blocks north of it not yet made and left to the stream.
        let to = [3_000, -500];
        let here = column_origin(to[0], to[1]);
        let unmade = [here[0], here[1] + 16];
        let north = Heading::looking(0.0);
        let mut ready = |origin| origin != unmade;
        let burst = views.teleport_burst(me, to, north, &bounds, 40, &mut ready, &mut missing);
        assert_eq!(burst.len(), 39);
        assert_eq!(burst[0], here);
        assert_eq!(missing, [unmade]);
        // Past the 29 close by, those ahead.
        let ahead = |&[x, z]: &[i32; 2]| z - here[1] > (x - here[0]).abs();
        assert!(burst[28..].iter().all(ahead), "{burst:?}");
        // Again there: only what it lacks, the unmade column first.
        let mut all = |_| true;
        let again = views.teleport_burst(me, to, north, &bounds, 2, &mut all, &mut Vec::new());
        assert_eq!(again[0], unmade);
        assert!(!burst.contains(&again[1]));
        // Positions the client sent before it took the teleport forget none of it ...
        for (pass, at) in [[40, 8], [72, 8], [104, 8]].into_iter().enumerate() {
            due(&mut views, at);
            assert!(
                burst.iter().all(|&origin| views.holds(me, origin)),
                "{pass}"
            );
        }
        // ... at most STALE_PASSES of them: the next forgets it as usual.
        due(&mut views, [136, 8]);
        assert!(burst.iter().all(|&origin| !views.holds(me, origin)));
        // Reported there, the stream goes on from the destination.
        views.teleport_burst(me, to, north, &bounds, 10, &mut |_| true, &mut Vec::new());
        due(&mut views, [to[0] + 3, to[1] - 2]);
        due(&mut views, [8, 8]);
        assert!(
            !views.holds(me, here),
            "arrived: a later position elsewhere forgets as usual"
        );
    }

    #[test]
    fn a_heading_ranks_what_lies_ahead_first() {
        let order = |heading: Heading| {
            let mut offsets = stream_offsets(192);
            offsets.sort_by(|&a, &b| heading.rank(a).total_cmp(&heading.rank(b)));
            offsets
        };
        // None: the nearest first, as the offsets come.
        assert_eq!(order(Heading::default()), stream_offsets(192));
        assert_eq!(Heading::new(f32::NAN, [f32::NAN; 3]), Heading::default());
        // A yaw of 0 faces +z, one of a quarter turn +x.
        let place = |order: &[[i32; 2]], at| order.iter().position(|&o| o == at).unwrap();
        let north = order(Heading::looking(0.0));
        let east = order(Heading::looking(std::f32::consts::FRAC_PI_2));
        assert!(place(&north, [0, 12]) < place(&north, [4, 0]));
        assert!(place(&east, [12, 0]) < place(&east, [0, 4]));
        // The 29 columns close by lead, behind too.
        assert!(place(&north, [0, -3]) < 29 && place(&north, [0, 4]) < 32);
        assert!(place(&north, [0, -4]) > 100);
        // All of a quarter of the circle ahead goes in the first half.
        let ahead = |&&[x, z]: &&[i32; 2]| z >= x.abs();
        let last = north.iter().rposition(|o| ahead(&o)).unwrap();
        assert!(last < north.len() / 2, "{last}");
        // Slower than a walk is standing.
        assert_eq!(Heading::new(0.0, [0.5, -30.0, 0.5]), Heading::looking(0.0));
    }

    #[test]
    fn a_held_back_stream_has_its_next_columns_made() {
        let mut views = ColumnViews::new(Some(StreamSettings { radius: 192 }));
        let bounds = Aabb::from_corners([-8_192, 0, -8_192], [8_191, 255, 8_191]);
        let me = SessionId(1);
        views.open(me, EntityId(7), &[]);
        let mut call = |budget, ready: bool| {
            let (mut made, mut missing) = (|_| ready, Vec::new());
            let north = Heading::looking(0.0);
            let at = [8, 8];
            let due =
                views.columns_due_ready(me, at, north, &bounds, budget, &mut made, &mut missing);
            (due, missing)
        };
        let (due, first) = call(0, false);
        assert!(due.is_empty());
        assert_eq!(first.len(), WARM);
        // Those, made since, are what goes once the stream may send.
        let (due, missing) = call(33, true);
        assert_eq!(due[..], first[..33]);
        assert!(missing.is_empty());
        assert!(views.waits(me));
    }

    #[test]
    fn view_waits_for_due_columns() {
        let mut views = ColumnViews::new(Some(StreamSettings { radius: 32 }));
        let bounds = Aabb::from_corners([-1_024, 0, -1_024], [1_023, 255, 1_023]);
        let me = SessionId(1);
        assert!(!views.waits(me));
        views.open(me, EntityId(7), &[]);
        assert!(!views.waits(me), "streaming starts with the first call");
        let mut missing = Vec::new();
        let mut call = |views: &mut ColumnViews, at, budget, ready: &dyn Fn([i32; 2]) -> bool| {
            let mut ready = |origin| ready(origin);
            let heading = Heading::default();
            let due =
                views.columns_due_ready(me, at, heading, &bounds, budget, &mut ready, &mut missing);
            due.len()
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

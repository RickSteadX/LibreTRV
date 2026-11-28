//! Map streaming as decisions: which map columns each player of a world made of them holds, which
//! go to it next as it moves, and which go to it again after a protection switch.
//!
//! A world of map columns that keeps column views ([`crate::InstanceConfig::column_views`]) keeps a
//! view for each player receiving them ([`crate::PlayerSeed::columns`]).
//! [`crate::Registry::columns_due`] forgets the held columns outside the circle around the player's
//! column ([`within_reach`]) and names those inside it it does not hold, nearest first, within the
//! budget the caller gives (OBSERVED, the hub capture: a circle of 12 columns,
//! docs/research/protocol-map/world.md section 2.4). A protection switch queues every held column
//! again ([`crate::Registry::resend_due`]); the client asks for a column it lacks while it holds
//! the four beside it (`WORLD_COLUMN_REQUEST`, FACT). The caller keeps the flow control, and a
//! budget of 0 sends nothing. Without streaming a player counts as holding every column
//! ([`crate::Instance::has_column`]).

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};

use libretrv_store::Aabb;

use crate::columns::COLUMN_EDGE;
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

/// What map streaming does in a world ([`crate::InstanceConfig::stream`]; trvd:
/// `world.map_stream` and `world.map_stream_radius`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamSettings {
    /// Columns within this many blocks of a player are sent to it, and a column it holds is
    /// forgotten once it lies farther ([`within_reach`]).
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

/// The map columns one player holds (module docs).
#[derive(Debug, Default)]
struct ColumnView {
    /// The columns it holds, by origin: the entry's from its entry on, and with streaming those
    /// streamed to it since, less those that left the circle.
    held: HashSet<[i32; 2]>,
    /// With streaming, the column it stood in when every column within the radius had been sent:
    /// nothing is due until it stands in another.
    settled: Option<[i32; 2]>,
    /// The columns it holds that go to it again in the variant in force, after a protection
    /// switch: the farthest first, so the nearest pops first.
    resend: Vec<[i32; 2]>,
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

    /// What streaming sends the player of `session` in the column `here` within `bounds`, at most
    /// `budget` columns (module docs): those due that `ready` passes, nearest first; the first
    /// [`WARM_AHEAD`] it does not pass go to `missing` ([`crate::ColumnTerrain::warm`]).
    pub(crate) fn columns_due_ready(
        &mut self,
        session: SessionId,
        here: [i32; 2],
        bounds: &Aabb,
        budget: usize,
        ready: &mut dyn FnMut([i32; 2]) -> bool,
        missing: &mut Vec<[i32; 2]>,
    ) -> Vec<[i32; 2]> {
        let (Some(stream), Some(view)) = (self.stream, self.views.get_mut(&session)) else {
            return Vec::new();
        };
        if view.settled == Some(here) {
            return Vec::new();
        }
        view.held
            .retain(|&origin| within_reach(here, origin, stream.radius));
        let mut due = Vec::new();
        // No budget: the player's connection has no room; it stays unsettled.
        let mut left = budget == 0;
        if !left {
            let (min, max) = (bounds.min(), bounds.max());
            // Columns wholly outside the world's bounds stay unsent.
            let inside = |at: i32, low: i32, high: i32| {
                at <= high && at.checked_add(COLUMN_EDGE - 1).is_none_or(|end| end >= low)
            };
            let [hx, hz] = here;
            for &[dx, dz] in &self.offsets {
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
                if view.held.contains(&origin) {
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
        }
        view.settled = (!left).then_some(here);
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
}

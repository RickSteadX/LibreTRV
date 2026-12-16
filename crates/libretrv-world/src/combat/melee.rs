//! What a melee attack whose ability has a melee volume reaches ([`MeleeReach`]): the shape its
//! prefab's melee component holds (FACT, `libretrv_content::tables::MeleeVolume`, read per class
//! from the install), placed as the client's melee component places it.
//!
//! - A shape on the attacker stands at its feet turned by its facing (FACT, `FUN_14076ebe0`) and
//!   hits a body it meets ([`MeleeReach::reaches_capsule`], a box's [`MeleeReach::reaches_box`];
//!   a player's place on its feet INFERRED); no block stands between (FACT, the client's melee
//!   tests no ray).
//! - A shape on a bone with a read animation ([`Sweep`]) sweeps the bone's place at every moment of
//!   the hit windows (FACT, docs/research/w13c-granny-swings.md section 4), one window a sweep
//!   ([`Sweep::of_window`], [`Sweep::of_hit`]).
//! - Without a read animation it sweeps S1's arc ([`HAND_REACH`], [`TARGET_RADIUS`],
//!   [`super::SWING_ARC`]; s8-combat section 3.3: hits to 3.03 blocks and 56° at p90, OBSERVED);
//!   without a facing, only what stands close ([`super::swing_hits`]).
//!
//! The attacker frame is the model's (OBSERVED, w13c section 5): y up, +z the facing, +x what a yaw
//! turns to (cos yaw, 0, −sin yaw), one unit a block.

use std::sync::Arc;

use libretrv_content::tables::{MeleeShape, MeleeVolume, SwingPath};

use super::{SWING_ARC, SWING_CLOSE, SWING_HEIGHT};
use crate::mobs;

/// How far from the attacker's axis the bone of its weapon hangs, on the ground plane, in blocks.
/// Ours: a hand's reach; with it, the boomeranger's swing reaches 3.15 blocks plus the target's
/// width, where S1's hits reached 3.03 (s8-combat section 3.3).
const HAND_REACH: f32 = 0.5;

/// Half the width of a target's body, in blocks (ours, from the mobs' hitbox 0x2A f0 =
/// [0.5, 1.5, 0.5], s7-spawn-and-chat section 3.4, read as half extents).
pub const TARGET_RADIUS: f32 = 0.5;

/// The most anchors one [`Sweep`] keeps (ours: the knight's two swings hold 14, the lancer's
/// four 22).
pub const MAX_ANCHORS: usize = 256;

/// The points of a target's body a shape without a closed form (a box, a wedge) is met at, from
/// its feet to its top (ours: 0.3 blocks apart on a mob's 2.5).
const BODY_POINTS: usize = 9;

/// One place of a bone during a swing, in the attacker frame (module docs).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anchor {
    /// The bone's place, in blocks from the attacker's feet.
    pub at: [f32; 3],
    /// The bone's turn, a unit quaternion (x, y, z, w).
    pub turn: [f32; 4],
}

/// The places a shape on a bone takes during a swing (module docs): every sample of each hit
/// window of each of the ability's animations, and each single hit.
#[derive(Clone, PartialEq)]
pub struct Sweep {
    anchors: Vec<Anchor>,
}

impl std::fmt::Debug for Sweep {
    /// Its anchors' count only: a strike's trace stays one line.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sweep")
            .field("anchors", &self.anchors.len())
            .finish()
    }
}

impl Sweep {
    /// The sweep of `anchors`, the first [`MAX_ANCHORS`] of the finite ones; `None` without one.
    #[must_use]
    pub fn new(anchors: impl IntoIterator<Item = Anchor>) -> Option<Self> {
        let anchors: Vec<Anchor> = anchors
            .into_iter()
            .filter_map(|anchor| {
                let finite = anchor.at.iter().chain(&anchor.turn).all(|v| v.is_finite());
                let len = anchor.turn.iter().map(|v| v * v).sum::<f32>().sqrt();
                (finite && len > 1e-3).then(|| Anchor {
                    at: anchor.at,
                    turn: anchor.turn.map(|v| v / len),
                })
            })
            .take(MAX_ANCHORS)
            .collect();
        (!anchors.is_empty()).then_some(Self { anchors })
    }

    /// The sweep of an ability's swings (`libretrv_content::tables::Swings::get`): the samples
    /// within each hit window, its ends and each single hit, of every variant.
    #[must_use]
    pub fn of(paths: &[SwingPath]) -> Option<Self> {
        let mut anchors = Vec::new();
        let mut take = |sample: Option<libretrv_content::tables::SwingSample>| {
            if let Some(sample) = sample {
                anchors.push(Anchor {
                    at: sample.position,
                    turn: sample.orientation,
                });
            }
        };
        for path in paths {
            for (begin, end) in path.hit_windows() {
                take(path.at(begin));
                for sample in path
                    .samples
                    .iter()
                    .filter(|sample| sample.time > begin && sample.time < end)
                {
                    take(Some(*sample));
                }
                take(path.at(end));
            }
            for hit in path.hits() {
                take(path.at(hit));
            }
        }
        Self::new(anchors)
    }

    /// The sweep of one hit window of `path`, from `begin` to `end` seconds into it: the
    /// samples within and its ends.
    #[must_use]
    pub fn of_window(path: &SwingPath, begin: f32, end: f32) -> Option<Self> {
        let anchor = |sample: libretrv_content::tables::SwingSample| Anchor {
            at: sample.position,
            turn: sample.orientation,
        };
        let inside = path
            .samples
            .iter()
            .filter(|sample| sample.time > begin && sample.time < end)
            .copied();
        Self::new(
            path.at(begin)
                .into_iter()
                .chain(inside)
                .chain(path.at(end))
                .map(anchor),
        )
    }

    /// The sweep of a single hit of `path` at `time` seconds into it: its one pose.
    #[must_use]
    pub fn of_hit(path: &SwingPath, time: f32) -> Option<Self> {
        Self::new(path.at(time).map(|sample| Anchor {
            at: sample.position,
            turn: sample.orientation,
        }))
    }

    /// Its anchors.
    #[must_use]
    pub fn anchors(&self) -> &[Anchor] {
        &self.anchors
    }
}

/// The reach of a melee volume (module docs): its shape, whether it hangs on a bone, and the
/// bone's sweep when the animation was read.
#[derive(Debug, Clone, PartialEq)]
pub struct MeleeReach {
    /// The shape (FACT, the install).
    pub shape: MeleeShape,
    /// Whether it hangs on a bone, which moves with the animation.
    pub on_bone: bool,
    /// Where the bone goes during the swing; `None` sweeps S1's arc.
    pub sweep: Option<Arc<Sweep>>,
}

impl MeleeReach {
    /// The reach of `volume`, sweeping S1's arc if on a bone.
    #[must_use]
    pub fn of(volume: &MeleeVolume) -> Self {
        Self {
            shape: volume.shape,
            on_bone: volume.bone.is_some(),
            sweep: None,
        }
    }

    /// The reach with its bone's `sweep` (for a shape on a bone).
    #[must_use]
    pub fn with_sweep(mut self, sweep: Option<Arc<Sweep>>) -> Self {
        if self.on_bone {
            self.sweep = sweep;
        }
        self
    }

    /// The reach of an attacker drawn at `scale` (0x2E f4): its bone's places scaled, its turns
    /// and its shape not (FACT `FUN_14076ebe0`, `FUN_1405fa2f0`, `FUN_14090bf70`).
    #[must_use]
    pub fn scaled(mut self, scale: f32) -> Self {
        if let Some(sweep) = self.sweep.as_deref() {
            let anchors = sweep.anchors.iter().map(|anchor| Anchor {
                at: anchor.at.map(|axis| axis * scale),
                ..*anchor
            });
            self.sweep = Sweep::new(anchors).map(Arc::new);
        }
        self
    }

    /// How far it reaches at most on the ground plane, a target's width included.
    #[must_use]
    pub fn radius(&self) -> f32 {
        if let Some(sweep) = self.sweep.as_deref() {
            let bound = bound(&self.shape);
            return sweep
                .anchors
                .iter()
                .map(|anchor| anchor.at[0].hypot(anchor.at[2]) + bound)
                .fold(0.0, f32::max)
                + TARGET_RADIUS;
        }
        let extent = self.shape.extent() + TARGET_RADIUS;
        if self.on_bone {
            extent + HAND_REACH
        } else {
            extent
        }
    }

    /// The heights it reaches, from the attacker's feet: (lowest, highest), a body's height
    /// not included.
    #[must_use]
    pub fn heights(&self) -> (f32, f32) {
        match self.sweep.as_deref() {
            Some(sweep) => {
                let bound = bound(&self.shape);
                sweep
                    .anchors
                    .iter()
                    .fold((f32::MAX, f32::MIN), |(low, high), anchor| {
                        (
                            low.min(anchor.at[1] - bound),
                            high.max(anchor.at[1] + bound),
                        )
                    })
            }
            None if self.on_bone => (-SWING_HEIGHT, SWING_HEIGHT),
            None => (0.0, 0.0),
        }
    }

    /// Whether a melee hit from feet at `at`, facing `yaw`, meets a target whose feet are at
    /// `target`, `radius` wide either way and `height` tall.
    #[must_use]
    pub fn reaches(
        &self,
        at: [f32; 3],
        yaw: Option<f32>,
        target: [f32; 3],
        radius: f32,
        height: f32,
    ) -> bool {
        let [dx, dy, dz] = [target[0] - at[0], target[1] - at[1], target[2] - at[2]];
        if ![dx, dy, dz].iter().all(|v| v.is_finite()) {
            return false;
        }
        let away = dx.hypot(dz);
        let Some(yaw) = yaw else {
            return away <= 2.0 * SWING_CLOSE && dy.abs() <= SWING_HEIGHT;
        };
        if let Some(sweep) = self.sweep.as_deref() {
            // The body's axis in the attacker frame (module docs).
            let (sin, cos) = yaw.sin_cos();
            let foot = [dx * cos - dz * sin, dy, dx * sin + dz * cos];
            let head = [foot[0], dy + height.max(0.0), foot[2]];
            return sweep
                .anchors
                .iter()
                .any(|anchor| meets(&self.shape, anchor, foot, head, radius));
        }
        if self.on_bone {
            let reach = HAND_REACH + self.shape.extent() + radius;
            return away <= reach
                && dy.abs() <= SWING_HEIGHT
                && (away <= SWING_CLOSE
                    || mobs::angle_between(mobs::yaw_to(at, target), yaw) <= SWING_ARC);
        }
        // In the shape's frame: forward along the facing, aside across it.
        let (sin, cos) = yaw.sin_cos();
        let ahead = dx * sin + dz * cos;
        let aside = dx * cos - dz * sin;
        // The target's body spans dy to dy + height; its point nearest the anchor's height.
        let (low, high) = (dy, dy + height.max(0.0));
        let level = 0.0f32.clamp(low, high);
        let overlaps = |from: f32, to: f32| low <= to && from <= high;
        match self.shape {
            MeleeShape::Sphere { radius: r } => {
                (aside * aside + ahead * ahead + level * level).sqrt() <= r + radius
            }
            MeleeShape::Box { size } => {
                let [x, y, z] = size.map(|v| v * 0.5);
                aside.abs() <= x + radius && ahead.abs() <= z + radius && overlaps(-y, y)
            }
            MeleeShape::Upright { radius: r, length } => {
                away <= r + radius && overlaps(-r, length + r)
            }
            MeleeShape::Lengthwise { radius: r, length } => {
                let along = ahead.clamp(0.0, length);
                let off = ahead - along;
                (aside * aside + off * off + level * level).sqrt() <= r + radius
            }
            MeleeShape::Wedge {
                near,
                far,
                length,
                height: tall,
            } => {
                if !(-radius..=length + radius).contains(&ahead) || !overlaps(0.0, tall) {
                    return false;
                }
                let share = if length > 0.0 {
                    (ahead / length).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                aside.abs() <= near + (far - near) * share + radius
            }
        }
    }

    /// Whether a melee hit from feet at `at`, facing `yaw`, meets a capsule of a compound body,
    /// every point within `radius` of the segment `core`: the shape placed as for a
    /// column, met by the capsule; without a facing or a read swing of a shape on a bone, the
    /// column's rule at the capsule's point nearest `at`.
    #[must_use]
    pub(crate) fn reaches_capsule(
        &self,
        at: [f32; 3],
        yaw: Option<f32>,
        core: ([f32; 3], [f32; 3]),
        radius: f32,
    ) -> bool {
        // Into the attacker frame (module docs).
        let frame = |yaw: f32, point: [f32; 3]| {
            let (sin, cos) = yaw.sin_cos();
            let [dx, dy, dz] = sub(point, at);
            [dx * cos - dz * sin, dy, dx * sin + dz * cos]
        };
        match (yaw, self.sweep.as_deref()) {
            (Some(yaw), Some(sweep)) => {
                let (a, b) = (frame(yaw, core.0), frame(yaw, core.1));
                let meets = |anchor: &Anchor| meets(&self.shape, anchor, a, b, radius);
                sweep.anchors.iter().any(meets)
            }
            (Some(yaw), None) if !self.on_bone => {
                let (a, b) = (frame(yaw, core.0), frame(yaw, core.1));
                meets(&self.shape, &FEET, a, b, radius)
            }
            _ => self.reaches(at, yaw, nearest(core.0, core.1, at), radius, 0.0),
        }
    }

    /// Whether a melee hit from feet at `at`, facing `yaw`, meets an upright box centred at
    /// `centre` with half sizes `half` (a chest's body, `crate::ability_entities::sweep::Aabb`):
    /// the shape placed as for a column, overlapping the box (FACT, the client's melee is a
    /// Bullet overlap of the shape with the bodies, `FUN_14076f060`, and a box body is a
    /// `btBoxShape` of half its size, `FUN_14090fe00`). Without a facing, or for a shape on a
    /// bone with no read swing, the column rule applies at the box's point nearest `at`.
    #[must_use]
    pub(crate) fn reaches_box(
        &self,
        at: [f32; 3],
        yaw: Option<f32>,
        centre: [f32; 3],
        half: [f32; 3],
    ) -> bool {
        // The box in the attacker frame (module docs): its axes turn with the facing.
        let placed = |yaw: f32| {
            let (sin, cos) = yaw.sin_cos();
            let [dx, dy, dz] = sub(centre, at);
            Solid {
                centre: [dx * cos - dz * sin, dy, dx * sin + dz * cos],
                axes: [[cos, 0.0, sin], [0.0, 1.0, 0.0], [-sin, 0.0, cos]],
                half,
            }
        };
        match (yaw, self.sweep.as_deref()) {
            (Some(yaw), Some(sweep)) => {
                let body = placed(yaw);
                (sweep.anchors.iter()).any(|anchor| overlaps(&self.shape, anchor, &body))
            }
            (Some(yaw), None) if !self.on_bone => overlaps(&self.shape, &FEET, &placed(yaw)),
            _ => {
                let near = |axis: usize| {
                    at[axis].clamp(centre[axis] - half[axis], centre[axis] + half[axis])
                };
                let feet = [near(0), centre[1] - half[1], near(2)];
                self.reaches(at, yaw, feet, 0.0, 2.0 * half[1])
            }
        }
    }
}

/// A shape's anchor at the attacker's feet, unturned: a shape not on a bone stands there.
const FEET: Anchor = Anchor {
    at: [0.0; 3],
    turn: [0.0, 0.0, 0.0, 1.0],
};

/// A box turned any way: its centre, its unit axes, and half its size along each.
#[derive(Clone, Copy, Debug)]
struct Solid {
    centre: [f32; 3],
    axes: [[f32; 3]; 3],
    half: [f32; 3],
}

impl Solid {
    /// How far `point` lies outside it, 0 within.
    fn distance(&self, point: [f32; 3]) -> f32 {
        let way = sub(point, self.centre);
        let off = [0, 1, 2].map(|k| (dot(way, self.axes[k]).abs() - self.half[k]).max(0.0));
        dot(off, off).sqrt()
    }

    /// How far the segment from `a` to `b` comes to it: the least of [`Solid::distance`] along
    /// it, which is convex, by golden-section search.
    fn segment_distance(&self, a: [f32; 3], b: [f32; 3]) -> f32 {
        let at = |t: f32| self.distance([0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * t));
        let golden = 0.5 * (5.0f32.sqrt() - 1.0);
        let (mut low, mut high) = (0.0f32, 1.0f32);
        for _ in 0..32 {
            let (x, y) = (high - golden * (high - low), low + golden * (high - low));
            if at(x) <= at(y) {
                high = y;
            } else {
                low = x;
            }
        }
        at(0.5 * (low + high)).min(at(0.0)).min(at(1.0))
    }

    /// Its corners, faces and edges for [`Hull::meets`].
    fn hull(&self) -> Hull {
        let corner = |k: usize| {
            let sign = |bit: usize| if k >> bit & 1 == 0 { -1.0 } else { 1.0 };
            [0, 1, 2].map(|i| {
                self.centre[i]
                    + (0..3)
                        .map(|j| sign(j) * self.half[j] * self.axes[j][i])
                        .sum::<f32>()
            })
        };
        Hull {
            corners: std::array::from_fn(corner),
            faces: [self.axes[0], self.axes[1], self.axes[2], [0.0; 3], [0.0; 3]],
            edges: [self.axes[0], self.axes[1], self.axes[2], [0.0; 3]],
        }
    }

    /// The same box seen from `anchor`'s frame: less its place, turned back by its turn.
    fn seen_from(&self, anchor: &Anchor) -> Self {
        let q = anchor.turn;
        let back = [-q[0], -q[1], -q[2], q[3]];
        Self {
            centre: rotate(back, sub(self.centre, anchor.at)),
            axes: self.axes.map(|axis| rotate(back, axis)),
            half: self.half,
        }
    }
}

/// A convex solid for the separating-axis test: its eight corners, the ways its faces face and
/// its edges run (zero where it has fewer).
struct Hull {
    corners: [[f32; 3]; 8],
    faces: [[f32; 3]; 5],
    edges: [[f32; 3]; 4],
}

impl Hull {
    /// A box shape's of whole size `size`, centred on its anchor.
    fn of_box(size: [f32; 3]) -> Self {
        let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        Solid {
            centre: [0.0; 3],
            axes,
            half: size.map(|side| side.abs() * 0.5),
        }
        .hull()
    }

    /// A wedge's ([`MeleeShape::Wedge`]): `near` either side at its anchor, `far` at `length`
    /// ahead, from its anchor's height to `height` above.
    fn of_wedge(near: f32, far: f32, length: f32, height: f32) -> Self {
        let corner = |k: usize| {
            let (wide, ahead) = if k & 4 == 0 {
                (near, 0.0)
            } else {
                (far, length)
            };
            let side = if k & 1 == 0 { -wide } else { wide };
            [side, if k & 2 == 0 { 0.0 } else { height }, ahead]
        };
        // The edges of its two slanted sides, on +x and on −x.
        let (plus, minus) = ([far - near, 0.0, length], [near - far, 0.0, length]);
        let up = [0.0, 1.0, 0.0];
        Self {
            corners: std::array::from_fn(corner),
            faces: [
                up,
                [0.0, 0.0, 1.0],
                cross(up, plus),
                cross(up, minus),
                [1.0, 0.0, 0.0],
            ],
            edges: [[1.0, 0.0, 0.0], up, plus, minus],
        }
    }

    /// Whether it and `other` overlap: no axis among their faces' ways and their edges' crossed
    /// parts the two apart (the separating-axis theorem; an extra axis never errs).
    fn meets(&self, other: &Self) -> bool {
        let crossed =
            (self.edges.iter()).flat_map(|e| other.edges.iter().map(move |f| cross(*e, *f)));
        let mut axes = self
            .faces
            .iter()
            .chain(&other.faces)
            .copied()
            .chain(crossed);
        !axes.any(|axis| {
            if dot(axis, axis) < 1e-12 {
                return false;
            }
            let span = |hull: &Self| {
                (hull.corners.iter().map(|&corner| dot(corner, axis)))
                    .fold((f32::MAX, f32::MIN), |(low, high), v| {
                        (low.min(v), high.max(v))
                    })
            };
            let ((a0, a1), (b0, b1)) = (span(self), span(other));
            a1 < b0 || b1 < a0
        })
    }
}

/// Whether `shape` placed at `anchor` overlaps `body`, a box in the attacker frame.
fn overlaps(shape: &MeleeShape, anchor: &Anchor, body: &Solid) -> bool {
    let body = body.seen_from(anchor);
    match *shape {
        MeleeShape::Sphere { radius } => body.distance([0.0; 3]) <= radius,
        MeleeShape::Upright { radius, length } => {
            body.segment_distance([0.0; 3], [0.0, length.max(0.0), 0.0]) <= radius
        }
        MeleeShape::Lengthwise { radius, length } => {
            body.segment_distance([0.0; 3], [0.0, 0.0, length.max(0.0)]) <= radius
        }
        MeleeShape::Box { size } => Hull::of_box(size).meets(&body.hull()),
        MeleeShape::Wedge {
            near,
            far,
            length,
            height,
        } => Hull::of_wedge(near, far, length, height).meets(&body.hull()),
    }
}

/// How far from its anchor `shape` reaches at most, in any direction.
pub(crate) fn bound(shape: &MeleeShape) -> f32 {
    match *shape {
        MeleeShape::Sphere { radius } => radius,
        MeleeShape::Box { size } => {
            (size[0] * size[0] + size[1] * size[1] + size[2] * size[2]).sqrt() * 0.5
        }
        MeleeShape::Upright { radius, length } | MeleeShape::Lengthwise { radius, length } => {
            length + radius
        }
        MeleeShape::Wedge {
            near,
            far,
            length,
            height,
        } => (far.max(near).powi(2) + length * length + height * height).sqrt(),
    }
}

/// Whether a body whose axis runs from `foot` to `head` (the attacker frame), `radius` wide,
/// meets `shape` placed at `anchor`.
fn meets(shape: &MeleeShape, anchor: &Anchor, foot: [f32; 3], head: [f32; 3], radius: f32) -> bool {
    // Into the shape's own frame: less the anchor's place, turned back by its turn.
    let local = |p: [f32; 3]| {
        let q = anchor.turn;
        rotate([-q[0], -q[1], -q[2], q[3]], sub(p, anchor.at))
    };
    let (a, b) = (local(foot), local(head));
    match *shape {
        MeleeShape::Sphere { radius: r } => point_segment(a, b, [0.0; 3]) <= r + radius,
        MeleeShape::Upright { radius: r, length } => {
            segment_segment(a, b, [0.0; 3], [0.0, length.max(0.0), 0.0]) <= r + radius
        }
        MeleeShape::Lengthwise { radius: r, length } => {
            segment_segment(a, b, [0.0; 3], [0.0, 0.0, length.max(0.0)]) <= r + radius
        }
        MeleeShape::Box { size } => body_points(a, b).any(|[x, y, z]| {
            let [hx, hy, hz] = size.map(|v| v.abs() * 0.5 + radius);
            x.abs() <= hx && y.abs() <= hy && z.abs() <= hz
        }),
        MeleeShape::Wedge {
            near,
            far,
            length,
            height,
        } => body_points(a, b).any(|[x, y, z]| {
            if !(-radius..=length + radius).contains(&z)
                || !(-radius..=height + radius).contains(&y)
            {
                return false;
            }
            let share = if length > 0.0 {
                (z / length).clamp(0.0, 1.0)
            } else {
                0.0
            };
            x.abs() <= near + (far - near) * share + radius
        }),
    }
}

/// [`BODY_POINTS`] points from `a` to `b`.
fn body_points(a: [f32; 3], b: [f32; 3]) -> impl Iterator<Item = [f32; 3]> {
    (0..BODY_POINTS).map(move |k| {
        let f = k as f32 / (BODY_POINTS - 1) as f32;
        [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * f)
    })
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// `v` turned by the unit quaternion `q` (x, y, z, w).
pub(crate) fn rotate(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    let u = [q[0], q[1], q[2]];
    let t = cross(u, v).map(|c| 2.0 * c);
    let w = cross(u, t);
    [0, 1, 2].map(|i| v[i] + q[3] * t[i] + w[i])
}

/// The distance from `p` to the segment from `a` to `b`.
fn point_segment(a: [f32; 3], b: [f32; 3], p: [f32; 3]) -> f32 {
    let c = nearest(a, b, p);
    dot(sub(p, c), sub(p, c)).sqrt()
}

/// The point of the segment from `a` to `b` nearest `p`.
fn nearest(a: [f32; 3], b: [f32; 3], p: [f32; 3]) -> [f32; 3] {
    let ab = sub(b, a);
    let len = dot(ab, ab);
    let t = if len > 0.0 {
        (dot(sub(p, a), ab) / len).clamp(0.0, 1.0)
    } else {
        0.0
    };
    [0, 1, 2].map(|i| a[i] + ab[i] * t)
}

/// The distance between the segments `p1`–`q1` and `p2`–`q2` ([`closest`]).
pub(crate) fn segment_segment(p1: [f32; 3], q1: [f32; 3], p2: [f32; 3], q2: [f32; 3]) -> f32 {
    let (s, t) = closest(p1, q1, p2, q2);
    let c1 = [0, 1, 2].map(|i| p1[i] + (q1[i] - p1[i]) * s);
    let c2 = [0, 1, 2].map(|i| p2[i] + (q2[i] - p2[i]) * t);
    dot(sub(c1, c2), sub(c1, c2)).sqrt()
}

/// Where along the segments `p1`–`q1` and `p2`–`q2` their closest points lie, each a share of
/// its segment (after Ericson's Real-Time Collision Detection 5.1.9).
pub(crate) fn closest(p1: [f32; 3], q1: [f32; 3], p2: [f32; 3], q2: [f32; 3]) -> (f32, f32) {
    let (d1, d2, r) = (sub(q1, p1), sub(q2, p2), sub(p1, p2));
    let (a, e, f) = (dot(d1, d1), dot(d2, d2), dot(d2, r));
    const TINY: f32 = 1e-9;
    if a <= TINY && e <= TINY {
        (0.0, 0.0)
    } else if a <= TINY {
        (0.0, (f / e).clamp(0.0, 1.0))
    } else {
        let c = dot(d1, r);
        if e <= TINY {
            ((-c / a).clamp(0.0, 1.0), 0.0)
        } else {
            let b = dot(d1, d2);
            let denom = a * e - b * b;
            let mut s = if denom > TINY {
                ((b * f - c * e) / denom).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let mut t = (b * s + f) / e;
            if t < 0.0 {
                t = 0.0;
                s = (-c / a).clamp(0.0, 1.0);
            } else if t > 1.0 {
                t = 1.0;
                s = ((b - c) / a).clamp(0.0, 1.0);
            }
            (s, t)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EAST: f32 = std::f32::consts::FRAC_PI_2;
    const AT: [f32; 3] = [0.0, 85.0, 0.0];

    #[test]
    fn a_chests_box_is_met_at_its_corners_and_missed_over_its_top_where_a_column_errs() {
        let (east, half, upright) = (Some(EAST), [0.5; 3], [0.0, 0.0, 0.0, 1.0]);
        let centre = |feet: [f32; 3]| [feet[0], feet[1] + 0.5, feet[2]];
        let column = |reach: &MeleeReach, feet| {
            reach.reaches(AT, east, feet, TARGET_RADIUS, super::super::MOB_HEIGHT)
        };
        // A ball of 0.8 about the feet meets a chest's corner 0.71 off, not a column 0.91 off.
        let ball = MeleeReach {
            shape: MeleeShape::Sphere { radius: 0.8 },
            on_bone: false,
            sweep: None,
        };
        let aside = [AT[0] + 1.0, AT[1], AT[2] + 1.0];
        assert!(ball.reaches_box(AT, east, centre(aside), half) && !column(&ball, aside));
        // A blade swung at 1.6 passes over a chest 1.5 ahead, which a column 2.5 tall takes; at
        // 0.9 it meets it.
        let blade = |height: f32| MeleeReach {
            shape: MeleeShape::Lengthwise {
                radius: 0.2,
                length: 2.45,
            },
            on_bone: true,
            sweep: Sweep::new([Anchor {
                at: [0.0, height, 0.0],
                turn: upright,
            }])
            .map(Arc::new),
        };
        let ahead = [AT[0] + 1.5, AT[1], AT[2]];
        assert!(
            column(&blade(1.6), ahead) && !blade(1.6).reaches_box(AT, east, centre(ahead), half)
        );
        assert!(blade(0.9).reaches_box(AT, east, centre(ahead), half));
        // The bard's wedge, 1.4 wide at 2 ahead, meets a chest 2.2 ahead 1.85 aside, not 2.0.
        let wedge = MeleeReach {
            shape: MeleeShape::Wedge {
                near: 0.5,
                far: 1.4,
                length: 2.0,
                height: 1.9,
            },
            on_bone: false,
            sweep: None,
        };
        let at = |aside: f32| centre([AT[0] + 2.2, AT[1], AT[2] - aside]);
        assert!(wedge.reaches_box(AT, east, at(1.85), half));
        assert!(!wedge.reaches_box(AT, east, at(2.0), half));
    }

    fn mob(at: &MeleeReach, target: [f32; 3]) -> bool {
        at.reaches(
            AT,
            Some(EAST),
            target,
            TARGET_RADIUS,
            super::super::MOB_HEIGHT,
        )
    }

    #[test]
    fn a_bone_s_shape_sweeps_the_arc_to_its_reach() {
        // The knight's capsule: 0.4 wide, 2.45 long, on the hand: 0.5 + 2.85 + 0.5.
        let knight = MeleeReach {
            shape: MeleeShape::Lengthwise {
                radius: 0.4,
                length: 2.45,
            },
            on_bone: true,
            sweep: None,
        };
        assert!((knight.radius() - 3.85).abs() < 1e-5);
        assert!(mob(&knight, [3.8, 85.0, 0.0]));
        assert!(!mob(&knight, [3.9, 85.0, 0.0]), "too far");
        assert!(!mob(&knight, [2.0, 87.5, 0.0]), "too high");
        assert!(!mob(&knight, [-2.0, 85.0, 0.0]), "behind");
        assert!(mob(&knight, [-0.9, 85.0, 0.0]), "close behind");
        // 50 degrees off the facing, within S1's arc; 70 degrees, outside it.
        let off = |deg: f32| {
            let r = deg.to_radians();
            [3.0 * r.cos(), 85.0, -3.0 * r.sin()]
        };
        assert!(mob(&knight, off(50.0)));
        assert!(!mob(&knight, off(70.0)));
        // The ninja's longer blade reaches farther than the knight's.
        let ninja = MeleeReach {
            shape: MeleeShape::Lengthwise {
                radius: 0.2,
                length: 3.25,
            },
            on_bone: true,
            sweep: None,
        };
        assert!(mob(&ninja, [4.2, 85.0, 0.0]) && !mob(&knight, [4.2, 85.0, 0.0]));
        // Without a facing, only what stands close.
        assert!(knight.reaches(AT, None, [-1.9, 85.0, 0.0], TARGET_RADIUS, 2.5));
        assert!(!knight.reaches(AT, None, [2.1, 85.0, 0.0], TARGET_RADIUS, 2.5));
    }

    #[test]
    fn a_wedge_on_the_attacker_reaches_its_own_length_and_width() {
        // The bard's: half 0.5 wide at the feet, 1.4 at 2 ahead, 1.9 tall.
        let bard = MeleeReach {
            shape: MeleeShape::Wedge {
                near: 0.5,
                far: 1.4,
                length: 2.0,
                height: 1.9,
            },
            on_bone: false,
            sweep: None,
        };
        assert!(mob(&bard, [2.4, 85.0, 0.0]));
        assert!(
            !mob(&bard, [2.6, 85.0, 0.0]),
            "beyond its length and a body"
        );
        // Facing east, aside is along -z/+z: 1.4 + 0.5 at its far end, 0.5 + 0.5 at the feet.
        assert!(mob(&bard, [2.0, 85.0, 1.8]));
        assert!(!mob(&bard, [2.0, 85.0, 2.0]));
        assert!(mob(&bard, [0.0, 85.0, 0.9]) && !mob(&bard, [0.0, 85.0, 1.1]));
        assert!(!mob(&bard, [-1.0, 85.0, 0.0]), "behind");
        // A body standing 2 below still reaches into it; one 2 above does not.
        assert!(mob(&bard, [1.0, 83.0, 0.0]));
        assert!(!mob(&bard, [1.0, 87.0, 0.0]));
        // The pirate's reaches 6.
        let pirate = MeleeReach {
            shape: MeleeShape::Wedge {
                near: 0.5,
                far: 1.4,
                length: 6.0,
                height: 1.9,
            },
            on_bone: false,
            sweep: None,
        };
        assert!(mob(&pirate, [6.4, 85.0, 0.0]) && !mob(&bard, [6.4, 85.0, 0.0]));
    }

    #[test]
    fn the_other_shapes_on_the_attacker() {
        let on = |shape| MeleeReach {
            shape,
            on_bone: false,
            sweep: None,
        };
        let sphere = on(MeleeShape::Sphere { radius: 10.0 });
        assert!(mob(&sphere, [-10.4, 85.0, 0.0]) && !mob(&sphere, [-10.6, 85.0, 0.0]));
        let block = on(MeleeShape::Box {
            size: [2.0, 2.0, 4.0],
        });
        // Facing east, the box's z (4 long) runs east.
        assert!(mob(&block, [2.4, 85.0, 0.0]) && !mob(&block, [2.6, 85.0, 0.0]));
        assert!(mob(&block, [0.0, 85.0, 1.4]) && !mob(&block, [0.0, 85.0, 1.6]));
        let column = on(MeleeShape::Upright {
            radius: 5.0,
            length: 15.0,
        });
        assert!(mob(&column, [0.0, 99.0, -5.4]) && !mob(&column, [0.0, 106.0, 0.0]));
        let lance = on(MeleeShape::Lengthwise {
            radius: 1.5,
            length: 8.0,
        });
        assert!(mob(&lance, [9.9, 85.0, 0.0]) && !mob(&lance, [10.1, 85.0, 0.0]));
        assert!(!mob(&lance, [-2.1, 85.0, 0.0]));
    }

    /// A quarter turn about y: the anchor's +z to the attacker frame's +x.
    fn quarter() -> [f32; 4] {
        let half = std::f32::consts::FRAC_PI_4;
        [0.0, half.sin(), 0.0, half.cos()]
    }

    fn swept(shape: MeleeShape, anchors: Vec<Anchor>) -> MeleeReach {
        MeleeReach {
            shape,
            on_bone: true,
            sweep: None,
        }
        .with_sweep(Sweep::new(anchors).map(Arc::new))
    }

    #[test]
    fn a_sweep_hits_where_its_bone_takes_the_shape_and_nowhere_else() {
        let blade = MeleeShape::Lengthwise {
            radius: 0.2,
            length: 3.0,
        };
        // Held out to the attacker's left (+x of its frame), a block up.
        let left = swept(
            blade,
            vec![Anchor {
                at: [0.3, 1.0, 0.0],
                turn: quarter(),
            }],
        );
        // Facing east, the frame's +z is +x and its +x is -z.
        assert!(mob(&left, [0.0, 85.0, -3.0]), "to the left");
        assert!(mob(&left, [0.0, 85.0, -3.9]), "the blade's end and a body");
        assert!(!mob(&left, [0.0, 85.0, -4.1]), "beyond it");
        assert!(!mob(&left, [3.0, 85.0, 0.0]), "ahead");
        assert!(!mob(&left, [0.0, 85.0, 3.0]), "to the right");
        assert!(!mob(&left, [0.0, 87.5, -3.0]), "above the blade");
        assert!(mob(&left, [0.0, 83.0, -3.0]), "a body reaching up to it");
        // Its reach on the ground: the anchor's 0.3, the blade's 3.2, a body's 0.5.
        assert!((left.radius() - 4.0).abs() < 1e-5, "{}", left.radius());
        let (low, high) = left.heights();
        assert!((low + 2.2).abs() < 1e-5 && (high - 4.2).abs() < 1e-5);
        // A sweep from the left to ahead: both, and what lies between.
        let turned = |deg: f32| {
            let half = deg.to_radians() / 2.0;
            Anchor {
                at: [0.0, 1.0, 0.0],
                turn: [0.0, half.sin(), 0.0, half.cos()],
            }
        };
        let arc = swept(blade, (0..=9).map(|k| turned(k as f32 * 10.0)).collect());
        let at = |deg: f32| {
            // `deg` from the facing towards the frame's +x (the attacker's left).
            let r = deg.to_radians();
            [2.5 * r.cos(), 85.0, -2.5 * r.sin()]
        };
        for deg in [0.0, 30.0, 45.0, 60.0, 90.0] {
            assert!(mob(&arc, at(deg)), "{deg}");
        }
        assert!(!mob(&arc, at(-60.0)) && !mob(&arc, at(150.0)));
        // Without a facing, only what is close, as before.
        assert!(!left.reaches(AT, None, [0.0, 85.0, -3.0], TARGET_RADIUS, 2.5));
    }

    #[test]
    fn a_sweep_takes_the_hit_windows_and_the_single_hits_of_every_variant() {
        use libretrv_content::tables::{SwingPath, SwingSample};
        let sample = |time: f32| SwingSample {
            time,
            position: [time, 1.0, 0.0],
            orientation: [0.0, 0.0, 0.0, 1.0],
        };
        let path = |events: Vec<(f32, &str)>| SwingPath {
            ability: "abilities/zq/swing".to_owned(),
            state: "melee_swing".to_owned(),
            variant: "v".to_owned(),
            animation: "models/zq.gr2".to_owned(),
            bone: "AP_r_prop".to_owned(),
            duration: 1.0,
            at_attack_speed: true,
            events: events.into_iter().map(|(t, e)| (t, e.to_owned())).collect(),
            samples: (0..=10).map(|k| sample(k as f32 / 10.0)).collect(),
        };
        let sweep = Sweep::of(&[
            path(vec![(0.25, "hit_begin"), (0.45, "hit_end")]),
            path(vec![(0.8, "hit")]),
        ])
        .unwrap();
        let xs: Vec<f32> = sweep.anchors().iter().map(|a| a.at[0]).collect();
        // The window's ends, the samples within it, and the single hit.
        let want = [0.25, 0.3, 0.4, 0.45, 0.8];
        assert_eq!(xs.len(), want.len(), "{xs:?}");
        for (x, w) in xs.iter().zip(want) {
            assert!((x - w).abs() < 1e-5, "{xs:?}");
        }
        // No event, no sweep: such an ability keeps S1's arc.
        assert!(Sweep::of(&[path(Vec::new())]).is_none());
        // Nothing but finite anchors, at most MAX_ANCHORS.
        let bad = Anchor {
            at: [f32::NAN, 0.0, 0.0],
            turn: [0.0, 0.0, 0.0, 1.0],
        };
        assert!(Sweep::new([bad]).is_none());
        let many = (0..MAX_ANCHORS + 9).map(|_| Anchor {
            at: [0.0; 3],
            turn: [0.0, 0.0, 0.0, 2.0],
        });
        let many = Sweep::new(many).unwrap();
        assert_eq!(many.anchors().len(), MAX_ANCHORS);
        assert!((many.anchors()[0].turn[3] - 1.0).abs() < 1e-6, "normalised");
    }

    #[test]
    fn the_other_shapes_on_a_bone() {
        let here = |shape| {
            swept(
                shape,
                vec![Anchor {
                    at: [0.0, 1.0, 1.0],
                    turn: quarter(),
                }],
            )
        };
        // East facing: the anchor stands 1 ahead (x 1), its +z along the world's -z.
        let sphere = here(MeleeShape::Sphere { radius: 1.0 });
        assert!(mob(&sphere, [2.4, 85.0, 0.0]) && !mob(&sphere, [2.6, 85.0, 0.0]));
        let block = here(MeleeShape::Box {
            size: [1.0, 1.0, 4.0],
        });
        assert!(mob(&block, [1.0, 85.0, -2.4]) && !mob(&block, [1.0, 85.0, -2.6]));
        assert!(mob(&block, [1.9, 85.0, 0.0]) && !mob(&block, [2.1, 85.0, 0.0]));
        let wedge = here(MeleeShape::Wedge {
            near: 0.5,
            far: 1.0,
            length: 3.0,
            height: 1.0,
        });
        assert!(mob(&wedge, [1.0, 85.0, -3.4]) && !mob(&wedge, [1.0, 85.0, -3.6]));
        assert!(!mob(&wedge, [1.0, 85.0, 1.0]), "behind its anchor");
        let column = here(MeleeShape::Upright {
            radius: 0.5,
            length: 2.0,
        });
        assert!(mob(&column, [1.0, 85.0, 0.9]) && !mob(&column, [1.0, 85.0, 1.1]));
    }
}

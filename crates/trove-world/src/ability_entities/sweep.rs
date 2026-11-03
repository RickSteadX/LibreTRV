//! The geometry of a projectile's 1/30 s step as the client's sweep runs it (FACT
//! `FUN_1408bde30`; docs/research/abilities-icemage.md section 3.7): what one step meets, in the
//! order its contacts are handled (`super::contact`).
//!
//! - The flight is the exe's semi-implicit Euler, the velocity first and then the position, in
//!   closed form: exact at every step's end, a short last step within 0.004 blocks (ours).
//! - Bodies: a zero-radius segment from the step's start to its end against each body's capsule
//!   core (`FUN_1408bd370` → `FUN_14090c260`), its entry the contact and its normal outward from
//!   the core; and a point probe of `PROBE_RADIUS` at the step's start (`FUN_1408bd530`), its
//!   normal against the velocity there. One contact a body, the probe's when both meet it; a
//!   body the projectile hit already is met too (`super::contact` hits it once).
//! - A body is met when the pair test passes (`FUN_14090e690`): the projectile's mask but bit 0
//!   holds the body's group, and the body's mask holds the projectile's group.
//! - Blocks, with mask bit 0: every cell the segment crosses, its start cell included, at its
//!   entry with its face's normal, none for a cell entered at the step's start (`FUN_1408bd140`
//!   → `FUN_140903c60`, `FUN_1408ff800`, `FUN_1408ff650`), when bullets meet its kind
//!   (`Blocks::bullet_block`). The probe is for bodies alone.
//! - The contacts are sorted by their squared distance from the step's start (`FUN_1408bcd70`),
//!   blocks before bodies at a tie (INFERRED from its partition, which swaps two equal records
//!   collected bodies first), bodies by id.
//! - A step that ends below `FALL_OUT_Y` removes the projectile with no impact
//!   (`FUN_140786630`); there is no floor.
//!
//! Bodies: a mob's or a dungeon chest's capsule from its prefab's 0x0A, unscaled (`Body::of`;
//! a chest's INFERRED, an object's capsule read as a creature's), one from its 0x2A box for a
//! mob of a wider compound shape (`Body::of_box`, ours), or the commonest roster body for a mob
//! without one ([`Body::MOB`], ours); a player's [`Body::PLAYER`], from its birth. The
//! install's chest has no body: its shape is of kind 4, which no reader reads. The candidates
//! are the hostile live ones, a healing projectile's friends and a 0x22A's owner, where troved
//! holds them at the sweep (`Sim::targets`): the exe's once-a-tick broadphase box leaves out at
//! most what gravity drops in a tick, about 0.02 blocks. Whether a dead mob keeps its body is UNKNOWN; troved's has
//! none.
//!
//! Left out: each block type's own box (type slot +0x50, unread), unit cells in its place; the
//! convex sweep of 0xAE f22 and f23 (off for the firefly's bullet); a 0xAE's bounce (f11 to f13, 0
//! in every ability prefab); lag compensation (the owner's +0x230, unread, and troved measures no
//! latency).

use trove_content::tables::RigidBody;

use crate::events::EntityId;
use crate::geom::BlockPos;
use crate::motion::Blocks;

use super::contact::REST_OFFSET;
use super::{Flight, STEP_SECONDS, TERRAIN_MASK, Target, distance, first_touch, lerp, unit};

/// The radius of the point probe at a step's start, in blocks (FACT `FUN_1408bd530`: 0.01).
pub(crate) const PROBE_RADIUS: f32 = 0.01;

/// Below this y a step removes its projectile with no impact (FACT `FUN_140786630`).
pub(crate) const FALL_OUT_Y: f32 = -10.0;

/// The most cells one step's walk visits (ours: a step of 170 blocks/s crosses about 17).
pub(crate) const MAX_CELLS: usize = 4096;

/// A body's capsule: every point within `radius` of a vertical core from `low` to `high` above
/// its feet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Capsule {
    /// Its radius, in blocks.
    pub radius: f32,
    /// Its core's foot above the entity's feet.
    pub low: f32,
    /// Its core's top above the entity's feet.
    pub high: f32,
}

impl Capsule {
    /// A mob's, from its prefab's 0x0A capsule of `radius` and `height` from tip to tip: never
    /// scaled by 0x2E f4; entering the world adds 1 to its height and lowers it 0.5, so its core
    /// has half the length |h + 1 − 2r| and its centre stands h/2 − 0.46 above the feet (FACT
    /// `FUN_1407f2ec0`, `FUN_14077c6a0`; OBSERVED, 108 of 108 traced pairs).
    #[must_use]
    pub const fn of_prefab(radius: f32, height: f32) -> Self {
        let half = (height + 1.0 - 2.0 * radius).abs() / 2.0;
        let centre = height / 2.0 - 0.46;
        Self {
            radius,
            low: centre - half,
            high: centre + half,
        }
    }

    /// Its centre above its feet.
    #[must_use]
    pub(crate) fn centre(&self) -> f32 {
        (self.low + self.high) / 2.0
    }

    /// The point of the core of the body on `feet` nearest `point`.
    fn nearest(&self, feet: [f32; 3], point: [f32; 3]) -> [f32; 3] {
        let y = point[1].clamp(feet[1] + self.low, feet[1] + self.high);
        [feet[0], y, feet[2]]
    }

    /// How far `point` lies outside the body on `feet`, below 0 inside it.
    #[must_use]
    pub fn gap(&self, feet: [f32; 3], point: [f32; 3]) -> f32 {
        distance(point, self.nearest(feet, point)) - self.radius
    }
}

/// What a sweep can touch of an entity (module docs): its capsule and its rigid body's collision
/// group (0x0A f12) and mask (f11).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Body {
    /// Its capsule.
    pub capsule: Capsule,
    /// The group it is in.
    pub group: i64,
    /// The groups it meets.
    pub mask: i64,
}

impl Body {
    /// A prefab's from its rigid body `rigid` (module docs): its capsule, unscaled
    /// ([`Capsule::of_prefab`]), with its group and mask; `None` for a shape of another kind.
    pub(crate) fn of(rigid: RigidBody) -> Option<Self> {
        let capsule = rigid.capsule?;
        Some(Self {
            capsule: Capsule::of_prefab(capsule.radius, capsule.height),
            group: rigid.group,
            mask: rigid.mask,
        })
    }

    /// A body of `rigid`'s group and mask whose shape is no capsule (a Titan's compound shape,
    /// unread), from its prefab's box `bounds` (0x2A f0, width, height and depth; ours): the
    /// upright capsule as wide as its narrower side, its core centred in its height; `None` for a
    /// box no wider than [`Body::MOB`]. Until a box body exists it is short of a long box: the
    /// Spike Walker's 5 × 2.5 × 7 gives a ball of radius 2.5 centred 1.25 up, a block short of
    /// the box's front and back and 1.25 above its top.
    pub(crate) fn of_box(bounds: [f32; 3], rigid: RigidBody) -> Option<Self> {
        let [width, height, depth] = bounds;
        let radius = width.min(depth) / 2.0;
        let half = (height / 2.0 - radius).max(0.0);
        (radius > Self::MOB.capsule.radius).then_some(Self {
            capsule: Capsule {
                radius,
                low: height / 2.0 - half,
                high: height / 2.0 + half,
            },
            group: rigid.group,
            mask: rigid.mask,
        })
    }

    /// A mob's whose prefab gives no capsule: the commonest roster body, a biped of radius 0.8 and
    /// 1.8 tall (ours), with the mask and the group of every roster mob (FACT, the install's
    /// census: 41 of 41 have mask 208 and group 4).
    pub const MOB: Self = Self {
        capsule: Capsule::of_prefab(0.8, 1.8),
        group: 4,
        mask: 208,
    };

    /// A player's: radius 0.6, 1.5 from tip to tip, group 2 and mask 0xF0 (FACT `FUN_1408d1450`,
    /// through the setters the schema names for 0x0A f12 and f11), standing on its feet
    /// (INFERRED).
    pub const PLAYER: Self = Self {
        capsule: Capsule {
            radius: 0.6,
            low: 0.6,
            high: 0.9,
        },
        group: 2,
        mask: 0xF0,
    };

    /// Whether a query of the collision mask `mask` and group `group` meets it (FACT
    /// `FUN_14090e690`): a sweep's asks with a projectile's 0xAE f6 but bit 0 (`FUN_1408bdb50`),
    /// an area hit's with the whole f6 (`FUN_140784880`), both with its f10.
    #[must_use]
    pub fn meets(&self, mask: i64, group: i64) -> bool {
        mask & self.group != 0 && self.mask & group != 0
    }
}

/// One step of a flight: from `from` to `to`, its velocity at its start `velocity`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Step {
    pub(crate) from: [f32; 3],
    pub(crate) to: [f32; 3],
    pub(crate) velocity: [f32; 3],
}

/// How a 0x22A's f13 turns it (FACT `FUN_140785e70`): back along its way.
const TURN_REVERSE: i64 = 1;

/// How a 0x22A's f13 turns it (as [`TURN_REVERSE`]): at its owner, by reflecting when it has none.
const TURN_AT_OWNER: i64 = 2;

/// What a turn leaves a 0x22A passing through: every body group, no block (FACT `FUN_1406319e0`).
pub(crate) const PIERCE_AFTER_TURN: i64 = -2;

/// What a step meets, where, and the normal there (zero for none).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Contact {
    pub(crate) point: [f32; 3],
    pub(crate) normal: [f32; 3],
    pub(crate) met: Met,
}

/// A contact's other side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Met {
    /// The body `body` of `target`.
    Body { target: Target, body: Body },
    /// A block of this hardness.
    Block { cell: BlockPos, hardness: u32 },
}

impl Flight {
    /// Where it is `t` seconds after its birth (module docs), at its last turn's point until that
    /// turn's time.
    #[must_use]
    pub fn at(&self, t: f32) -> [f32; 3] {
        let t = (t - self.since).max(0.0);
        let fall = 0.5 * self.gravity * t * (t + STEP_SECONDS);
        [
            self.origin[0] + self.velocity[0] * t,
            self.origin[1] + self.velocity[1] * t + fall,
            self.origin[2] + self.velocity[2] * t,
        ]
    }

    /// The next of its steps not yet swept that begins before `ahead` seconds after its birth and
    /// before its life ends, counted as swept; `None` when there is none.
    pub(crate) fn next_step(&mut self, ahead: f32) -> Option<Step> {
        let begin = self.swept();
        if begin >= ahead.min(self.life) {
            return None;
        }
        let end = (begin + STEP_SECONDS).min(self.life);
        self.steps += 1;
        Some(Step {
            from: self.at(begin),
            to: self.at(end),
            velocity: self.velocity_at(begin),
        })
    }

    /// Its velocity `t` seconds after its birth.
    fn velocity_at(&self, t: f32) -> [f32; 3] {
        let [x, y, z] = self.velocity;
        [x, y + self.gravity * (t - self.since).max(0.0), z]
    }

    /// How many seconds after its birth its swept steps reach.
    #[allow(clippy::cast_precision_loss)]
    pub(crate) fn swept(&self) -> f32 {
        self.steps as f32 * STEP_SECONDS
    }

    /// Whether it has turned: its hit is its s1.f1 (FACT `FUN_1406319e0`).
    pub(crate) fn has_turned(&self) -> bool {
        self.returner
            .as_ref()
            .is_some_and(|turning| turning.made > 0)
    }

    /// Whether what it meets of `group` turns it (FACT `FUN_140631920`, `FUN_1407844d0`).
    pub(crate) fn turns_on(&self, group: i64) -> bool {
        self.returner
            .as_ref()
            .is_some_and(|turning| turning.made < turning.turns && turning.on & group != 0)
    }

    /// Where its distance turns it, at the end of its swept steps, and the normal there: against
    /// its way (FACT `FUN_140631b40`); `None` while it does not.
    pub(crate) fn distance_turn(&self) -> Option<([f32; 3], [f32; 3])> {
        let turning = self.returner.as_ref()?;
        let at = self.at(self.swept());
        (turning.made < turning.turns && distance(at, turning.start) > turning.distance).then(
            || {
                let way = unit(self.velocity_at(self.swept()));
                (at, way.map_or([0.0; 3], |way| way.map(|axis| -axis)))
            },
        )
    }

    /// Turns it at `at`, whose normal is `normal`, with its owner's body's centre at `aim`, from
    /// the end of its swept steps (FACT `FUN_140785e70`, `FUN_1406319e0`; a walk ends at the turn,
    /// the rest of its step lost, `FUN_1408bd970`): the point moved along the normal, and aimed
    /// once, straight on from there; a body it hit stays hit.
    pub(crate) fn turn(&mut self, at: [f32; 3], normal: [f32; 3], aim: Option<[f32; 3]>) {
        let now = self.swept();
        let velocity = self.velocity_at(now);
        let Some(turning) = &mut self.returner else {
            return;
        };
        let along: f32 = (0..3).map(|axis| velocity[axis] * normal[axis]).sum();
        let reflected = [0, 1, 2].map(|axis| velocity[axis] - 2.0 * along * normal[axis]);
        let speed = distance([0.0; 3], velocity);
        let way = match (turning.mode, aim) {
            (TURN_REVERSE, _) => velocity.map(|axis| -axis),
            (TURN_AT_OWNER, Some(aim)) => unit([0, 1, 2].map(|axis| aim[axis] - at[axis]))
                .map_or(reflected, |way| way.map(|axis| axis * speed)),
            _ => reflected,
        };
        self.velocity = way.map(|axis| axis * turning.speed_factor);
        self.origin = [0, 1, 2].map(|axis| at[axis] + REST_OFFSET * normal[axis]);
        self.since = now;
        self.pierce = PIERCE_AFTER_TURN;
        turning.made += 1;
    }
}

/// Every contact of `step` of `flight` with the bodies of `targets` and the blocks of `blocks`,
/// in the order they are handled (module docs).
pub(crate) fn contacts(
    step: &Step,
    flight: &Flight,
    targets: &[Target],
    blocks: &Blocks,
) -> Vec<Contact> {
    let mut met: Vec<Contact> = targets
        .iter()
        .filter_map(|target| body_contact(step, flight, *target))
        .collect();
    if flight.mask & TERRAIN_MASK != 0 {
        met.extend(block_contacts(step, blocks));
    }
    let from = step.from;
    let order = |contact: &Contact| match contact.met {
        Met::Block { .. } => (0, EntityId(0)),
        Met::Body { target, .. } => (1, target.entity),
    };
    met.sort_by(|x, y| {
        let (dx, dy) = (distance(from, x.point), distance(from, y.point));
        (dx * dx)
            .total_cmp(&(dy * dy))
            .then(order(x).cmp(&order(y)))
    });
    met
}

/// The contact of `step` with the body of `target`, when `flight` meets it (module docs).
fn body_contact(step: &Step, flight: &Flight, target: Target) -> Option<Contact> {
    let body = target
        .body
        .filter(|body| body.meets(flight.mask & !TERRAIN_MASK, flight.group))?;
    let gap = |along: f32| {
        body.capsule
            .gap(target.feet, lerp(step.from, step.to, along))
    };
    let (point, normal) = if gap(0.0) <= PROBE_RADIUS {
        let back = unit(step.velocity).map_or([0.0; 3], |way| way.map(|axis| -axis));
        (step.from, back)
    } else {
        let point = lerp(step.from, step.to, first_touch(gap)?);
        let core = body.capsule.nearest(target.feet, point);
        let out = unit([0, 1, 2].map(|axis| point[axis] - core[axis]));
        (point, out.unwrap_or([0.0; 3]))
    };
    Some(Contact {
        point,
        normal,
        met: Met::Body { target, body },
    })
}

/// The contacts of `step` with the blocks bullets meet (module docs).
fn block_contacts(step: &Step, blocks: &Blocks) -> Vec<Contact> {
    cells(step.from, step.to)
        .into_iter()
        .filter_map(|(cell, along, normal)| {
            let hardness = blocks.bullet_block(cell)?;
            Some(Contact {
                point: lerp(step.from, step.to, along),
                normal,
                met: Met::Block { cell, hardness },
            })
        })
        .collect()
}

/// Where the segment from `from` to `to` first enters a block bullets meet, and the normal of the
/// face it enters by (zero when `from`'s own cell is one): a throw's wall pull-back (FACT
/// `FUN_1409004b0`, the same walk).
pub(crate) fn first_block(
    from: [f32; 3],
    to: [f32; 3],
    blocks: &Blocks,
) -> Option<([f32; 3], [f32; 3])> {
    let (_, along, normal) = cells(from, to)
        .into_iter()
        .find(|(cell, ..)| blocks.bullet_block(*cell).is_some())?;
    Some((lerp(from, to, along), normal))
}

/// The cells the segment from `from` to `to` crosses, in order, each with the share of the way
/// at which it enters and the normal of the face it enters by, none for one entered at 0: the
/// start cell first (an Amanatides–Woo walk, at most [`MAX_CELLS`]).
#[allow(clippy::cast_possible_truncation)]
fn cells(from: [f32; 3], to: [f32; 3]) -> Vec<(BlockPos, f32, [f32; 3])> {
    let way = [0, 1, 2].map(|axis| to[axis] - from[axis]);
    let mut cell = from.map(|axis| axis.floor() as i32);
    let step = way.map(|axis| if axis > 0.0 { 1 } else { -1 });
    let mut next = [0, 1, 2].map(|axis| match way[axis] {
        d if d > 0.0 => (cell[axis] as f32 + 1.0 - from[axis]) / d,
        d if d < 0.0 => (cell[axis] as f32 - from[axis]) / d,
        _ => f32::INFINITY,
    });
    let delta = way.map(|axis| 1.0 / axis.abs());
    let pos = |cell: [i32; 3]| BlockPos::new(cell[0], cell[1], cell[2]);
    let mut out = vec![(pos(cell), 0.0, [0.0; 3])];
    while out.len() < MAX_CELLS {
        let axis = (0..3)
            .min_by(|&x, &y| next[x].total_cmp(&next[y]))
            .unwrap_or(0);
        let along = next[axis];
        if !along.is_finite() || along > 1.0 {
            break;
        }
        cell[axis] += step[axis];
        let mut normal = [0.0; 3];
        // None on the step's start, a face it starts on (FACT `FUN_1408ff800` takes an entry
        // only past 0, `FUN_1408ff650` zeroes the normal).
        if along > 0.0 {
            normal[axis] = if step[axis] > 0 { -1.0 } else { 1.0 };
        }
        out.push((pos(cell), along.max(0.0), normal));
        next[axis] += delta[axis];
    }
    out
}

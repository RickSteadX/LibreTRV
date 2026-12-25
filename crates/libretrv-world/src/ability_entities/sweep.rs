//! The geometry of a projectile's 1/30 s step as the client's sweep runs it
//! (`FUN_1408bde30`): what one step meets, in the
//! order its contacts are handled (`super::contact`).

use std::sync::Arc;

use libretrv_content::tables::{RigidBody, SwingSample};

use crate::combat::rotate;
use crate::events::EntityId;
use crate::geom::BlockPos;
use crate::motion::Blocks;

use super::cells::turned;
use super::contact::REST_OFFSET;
use super::{Flight, STEP_SECONDS, TERRAIN_MASK, Target, distance, first_touch, lerp, unit};

/// The radius of the point probe at a step's start, in blocks (`FUN_1408bd530`: 0.01).
pub(crate) const PROBE_RADIUS: f32 = 0.01;

/// Below this y a step removes its projectile with no impact (`FUN_140786630`).
pub(crate) const FALL_OUT_Y: f32 = -10.0;

/// The most cells one step's walk visits (a step of 170 blocks/s crosses about 17).
pub(crate) const MAX_CELLS: usize = 4096;

/// How much wider than a body's bounding ball and the flight's radius the broad phase looks, a
/// sight line's too, in blocks (far above the rounding of the touch search's distances).
pub(crate) const BROAD_SLACK: f32 = 0.25;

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
    /// A player's: radius 0.6, 1.5 from tip to tip (`FUN_1408d1450`), standing on its feet.
    pub const PLAYER: Self = Self {
        radius: 0.6,
        low: 0.6,
        high: 0.9,
    };

    /// A mob's, from its prefab's 0x0A capsule of `radius` and `height` from tip to tip, never
    /// scaled by 0x2E f4. Entering the world adds 1 to its height and lowers it 0.5. So its core
    /// has half the length |h + 1 - 2r|. Its centre stands h/2 - 0.46 above the feet
    /// (`FUN_1407f2ec0`, `FUN_14077c6a0`).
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

    /// A dungeon prop's, from its prefab's 0x0A capsule of `radius` and `height` from tip to tip.
    /// It stands on its feet, never shorter than its ball, probably as a player's does. A totem's
    /// ball of radius 1 then fills its 0x2A bounds of 2. The creature rule's would sink half of
    /// it under its floor.
    #[must_use]
    pub(crate) fn standing(radius: f32, height: f32) -> Self {
        Self {
            radius,
            low: radius,
            high: (height - radius).max(radius),
        }
    }

    /// Its centre above its feet.
    #[must_use]
    pub(crate) fn centre(&self) -> f32 {
        (self.low + self.high) / 2.0
    }

    /// Its core on `feet`.
    pub(crate) fn core(&self, feet: [f32; 3]) -> Core {
        let [x, y, z] = feet;
        Core {
            from: [x, y + self.low, z],
            to: [x, y + self.high, z],
            radius: self.radius,
        }
    }

    /// How far `point` lies outside the body on `feet`, below 0 inside it.
    #[must_use]
    pub fn gap(&self, feet: [f32; 3], point: [f32; 3]) -> f32 {
        self.core(feet).gap(point)
    }
}

/// A body's box, its 0x0A shape of kind 2: axis-aligned (`KShapeType` 2 is an AABB). Its f3 is
/// its whole size. For a melee shape `FUN_14090b390` takes half of it each way; for a body's
/// it's a guess. It's never scaled or turned, its centre half its height above the feet. The
/// chest's model stands on its floor, and its 0x2A bounds equal the box. The client's icicles
/// shatter on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    /// Half its size along x, y and z, in blocks.
    pub half: [f32; 3],
}

impl Aabb {
    /// A prefab's, from its 0x0A box's whole size.
    #[must_use]
    pub(crate) fn of_prefab(size: [f32; 3]) -> Self {
        Self {
            half: size.map(|side| side / 2.0),
        }
    }

    /// Its centre on `feet`.
    #[must_use]
    pub(crate) fn centre(&self, feet: [f32; 3]) -> [f32; 3] {
        [feet[0], feet[1] + self.half[1], feet[2]]
    }

    /// How far `point` lies off its faces on `feet` along each axis, below 0 within them, and
    /// on which side of its centre.
    fn off(&self, feet: [f32; 3], point: [f32; 3]) -> ([f32; 3], [bool; 3]) {
        let centre = self.centre(feet);
        let way = [0, 1, 2].map(|axis| point[axis] - centre[axis]);
        let off = [0, 1, 2].map(|axis| way[axis].abs() - self.half[axis]);
        (off, way.map(|axis| axis < 0.0))
    }

    /// How far `point` lies outside it on `feet`, below 0 inside it.
    #[must_use]
    pub(crate) fn gap(&self, feet: [f32; 3], point: [f32; 3]) -> f32 {
        let (off, _) = self.off(feet, point);
        let inside = off[0].max(off[1]).max(off[2]).min(0.0);
        distance([0.0; 3], off.map(|axis| axis.max(0.0))) + inside
    }

    /// The outward normal at `point` near it on `feet`: the face's it lies farthest off.
    fn normal(&self, feet: [f32; 3], point: [f32; 3]) -> [f32; 3] {
        let (off, below) = self.off(feet, point);
        let face = (0..3)
            .max_by(|&x, &y| off[x].total_cmp(&off[y]))
            .unwrap_or(0);
        let mut normal = [0.0; 3];
        normal[face] = if below[face] { -1.0 } else { 1.0 };
        normal
    }
}

/// A capsule where it stands: every point within `radius` of the segment from `from` to `to`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Core {
    pub(crate) from: [f32; 3],
    pub(crate) to: [f32; 3],
    pub(crate) radius: f32,
}

impl Core {
    /// The point of its segment nearest `point`: an upright one's at that point's height.
    pub(crate) fn nearest(&self, point: [f32; 3]) -> [f32; 3] {
        let (from, to) = (self.from, self.to);
        if from[0] == to[0] && from[2] == to[2] {
            return [
                from[0],
                point[1].clamp(from[1].min(to[1]), from[1].max(to[1])),
                from[2],
            ];
        }
        let way = [0, 1, 2].map(|axis| to[axis] - from[axis]);
        let dot = |a: [f32; 3]| (0..3).map(|axis| a[axis] * way[axis]).sum::<f32>();
        let along = dot([0, 1, 2].map(|axis| point[axis] - from[axis])) / dot(way);
        lerp(from, to, along.clamp(0.0, 1.0))
    }

    /// How far `point` lies outside it, below 0 inside it.
    pub(crate) fn gap(&self, point: [f32; 3]) -> f32 {
        distance(point, self.nearest(point)) - self.radius
    }
}

/// A compound body's shape (`libretrv_content::tables::BodyPart`) at its bone in its skeleton's
/// rest pose or as it plays, in the model's frame (x to its left, y up, z ahead).
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub bone: Arc<str>,
    /// Where its bone stands and its turn, in model units: in its skeleton's rest pose, or as its
    /// mob plays (`Body::posed`).
    pub pose: SwingSample,
    /// Its offset, in model units, not turned by its bone.
    pub offset: [f32; 3],
    /// Half its core, along its axis in its bone's frame, in blocks.
    pub half: [f32; 3],
    pub radius: f32,
}

/// At the origin, unturned.
const UNPOSED: SwingSample = SwingSample {
    time: 0.0,
    position: [0.0; 3],
    orientation: [0.0, 0.0, 0.0, 1.0],
};

impl Part {
    /// Its core on `feet`, facing `yaw`, drawn at `scale`: its centre's place, never its core or
    /// its radius, times the scale (`FUN_1408c7fb0`).
    fn core(&self, feet: [f32; 3], yaw: f32, scale: f32) -> Core {
        let at = self.pose.position;
        let centre = turned([0, 1, 2].map(|k| (at[k] + self.offset[k]) * scale), yaw);
        let half = turned(rotate(self.pose.orientation, self.half), yaw);
        Core {
            from: [0, 1, 2].map(|axis| feet[axis] + centre[axis] - half[axis]),
            to: [0, 1, 2].map(|axis| feet[axis] + centre[axis] + half[axis]),
            radius: self.radius,
        }
    }
}

/// What a body is made of.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// One upright capsule.
    Capsule(Capsule),
    Box(Aabb),
    /// A compound's shapes, each a capsule or a ball.
    Compound(Arc<[Part]>),
}

/// What a sweep can touch of an entity: its shape and its rigid body's collision
/// group (0x0A f12) and mask (f11).
#[derive(Clone, Debug, PartialEq)]
pub struct Body {
    pub shape: Shape,
    /// The group it is in.
    pub group: i64,
    /// The groups it meets.
    pub mask: i64,
}

impl Body {
    /// A prefab's from its rigid body `rigid`: its capsule, unscaled
    /// ([`Capsule::of_prefab`]), or its box ([`Aabb::of_prefab`]), with its group and mask; `None`
    /// for a shape of another kind.
    pub(crate) fn of(rigid: &RigidBody) -> Option<Self> {
        let shape = match (rigid.capsule, rigid.aabb) {
            (Some(capsule), _) => {
                Shape::Capsule(Capsule::of_prefab(capsule.radius, capsule.height))
            }
            (None, Some(size)) => Shape::Box(Aabb::of_prefab(size)),
            (None, None) => return None,
        };
        Some(Self {
            shape,
            group: rigid.group,
            mask: rigid.mask,
        })
    }

    /// A prefab's from its rigid body `rigid` of a compound shape. Each part is at its bone
    /// where `rest` has it, else at the origin unturned, as a bone its skeleton lacks
    /// (`FUN_14053b880`; [`Part`]). `None` for a shape of another kind.
    pub(crate) fn compound(
        rigid: &RigidBody,
        rest: impl Fn(&str) -> Option<SwingSample>,
    ) -> Option<Self> {
        let part = |part: &libretrv_content::tables::BodyPart| Part {
            bone: part.bone.as_str().into(),
            pose: rest(&part.bone).unwrap_or(UNPOSED),
            offset: part.offset,
            half: part.axis.map(|axis| axis * part.core / 2.0),
            radius: part.radius,
        };
        (!rigid.parts.is_empty()).then(|| Self {
            shape: Shape::Compound(rigid.parts.iter().map(part).collect()),
            group: rigid.group,
            mask: rigid.mask,
        })
    }

    /// A dungeon prop's from its rigid body `rigid`: as [`Body::of`], but a capsule
    /// stands on its feet ([`Capsule::standing`]).
    pub(crate) fn of_prop(rigid: &RigidBody) -> Option<Self> {
        let mut body = Self::of(rigid)?;
        if let Some(capsule) = rigid.capsule {
            body.shape = Shape::Capsule(Capsule::standing(capsule.radius, capsule.height));
        }
        Some(body)
    }

    /// A mob's whose prefab gives no capsule: the commonest roster body, a biped of radius 0.8 and
    /// 1.8 tall. It has the mask and the group of every roster mob (mask 208 and group 4).
    pub const MOB: Self = Self {
        shape: Shape::Capsule(Capsule::of_prefab(0.8, 1.8)),
        group: 4,
        mask: 208,
    };

    /// A player's: [`Capsule::PLAYER`], group 2 and mask 0xF0 (`FUN_1408d1450`, through the
    /// setters the schema names for 0x0A f12 and f11).
    pub const PLAYER: Self = Self {
        shape: Shape::Capsule(Capsule::PLAYER),
        group: 2,
        mask: 0xF0,
    };

    /// It with a compound's parts at their bones where `pose` has them now (`FUN_1408c7cb0`:
    /// each tick re-places them in the playing pose), else as they were; as it is for a capsule.
    pub(crate) fn posed(&self, pose: impl Fn(&str) -> Option<SwingSample>) -> Self {
        let Shape::Compound(parts) = &self.shape else {
            return self.clone();
        };
        let part = |part: &Part| Part {
            pose: pose(&part.bone).unwrap_or(part.pose),
            ..part.clone()
        };
        Self {
            shape: Shape::Compound(parts.iter().map(part).collect()),
            ..self.clone()
        }
    }

    /// It without its compound's first shape on `bone`, as a part that comes off there takes it
    /// (`FUN_1408c7330`, without case); `None` where it holds none.
    pub(crate) fn without(&self, bone: &str) -> Option<Self> {
        let Shape::Compound(parts) = &self.shape else {
            return None;
        };
        let at = parts
            .iter()
            .position(|part| part.bone.eq_ignore_ascii_case(bone))?;
        let mut parts = parts.to_vec();
        parts.remove(at);
        Some(Self {
            shape: Shape::Compound(parts.into()),
            ..self.clone()
        })
    }

    #[must_use]
    pub(crate) fn is_compound(&self) -> bool {
        matches!(self.shape, Shape::Compound(_))
    }

    /// Its centre above its feet: its capsule's, its box's; 0 for a compound's.
    pub(crate) fn centre(&self) -> f32 {
        match &self.shape {
            Shape::Capsule(capsule) => capsule.centre(),
            Shape::Box(aabb) => aabb.half[1],
            Shape::Compound(_) => 0.0,
        }
    }

    /// Its capsules on `feet`, facing `yaw`, drawn at `scale`; none for a box.
    pub(crate) fn cores(
        &self,
        feet: [f32; 3],
        yaw: f32,
        scale: f32,
    ) -> impl Iterator<Item = Core> + '_ {
        let (capsule, parts) = match &self.shape {
            Shape::Capsule(capsule) => (Some(capsule.core(feet)), &[][..]),
            Shape::Box(_) => (None, &[][..]),
            Shape::Compound(parts) => (None, &parts[..]),
        };
        capsule
            .into_iter()
            .chain(parts.iter().map(move |part| part.core(feet, yaw, scale)))
    }

    /// The radius of a ball about its feet that holds it, facing `yaw`, drawn at `scale`: from its
    /// capsules' ends and radii and its box's corners.
    pub(crate) fn reach(&self, yaw: f32, scale: f32) -> f32 {
        let feet = [0.0; 3];
        let cores = self
            .cores(feet, yaw, scale)
            .map(|core| distance(feet, core.from).max(distance(feet, core.to)) + core.radius);
        let boxed = self.aabb().map(|aabb| {
            let [x, y, z] = aabb.half;
            distance(feet, [x, 2.0 * y, z])
        });
        cores.chain(boxed).fold(0.0, f32::max)
    }

    /// Whether it may, on `feet`, meet something in the ball `(centre, radius)`. A compound always
    /// may: its shapes stand where its pose has them.
    pub(crate) fn may_meet(&self, feet: [f32; 3], (centre, radius): ([f32; 3], f32)) -> bool {
        self.is_compound() || distance(feet, centre) <= radius + self.reach(0.0, 1.0)
    }

    /// Its box, when it is one.
    pub(crate) fn aabb(&self) -> Option<Aabb> {
        match self.shape {
            Shape::Box(aabb) => Some(aabb),
            _ => None,
        }
    }

    /// Whether a query of the collision mask `mask` and group `group` meets it
    /// (`FUN_14090e690`): a sweep's asks with a projectile's 0xAE f6 but bit 0 (`FUN_1408bdb50`),
    /// an area hit's with the whole f6 (`FUN_140784880`), both with its f10.
    #[must_use]
    pub(crate) fn meets(&self, mask: i64, group: i64) -> bool {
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

/// How a 0x22A's f13 turns it (`FUN_140785e70`): back along its way.
const TURN_REVERSE: i64 = 1;

/// How a 0x22A's f13 turns it (as [`TURN_REVERSE`]): at its owner, by reflecting when it has none.
const TURN_AT_OWNER: i64 = 2;

/// What a turn leaves a 0x22A passing through: every body group, no block (`FUN_1406319e0`).
pub(crate) const PIERCE_AFTER_TURN: i64 = -2;

/// What a step meets, where, and the normal there (zero for none).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Contact {
    pub(crate) point: [f32; 3],
    pub(crate) normal: [f32; 3],
    pub(crate) met: Met,
}

/// A contact's other side.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Met {
    /// The body `body` of `target`.
    Body { target: Target, body: Body },
    /// A block of this hardness.
    Block { cell: BlockPos, hardness: u32 },
}

impl Flight {
    /// Where it is `t` seconds after its birth, at its last turn's point until that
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

    /// A ball that holds all that its steps not yet swept that begin before `ahead` seconds after
    /// its birth may meet or its area at a contact take; `None` for one that may turn.
    pub(crate) fn ball(&self, ahead: f32) -> Option<([f32; 3], f32)> {
        if self.returner.is_some() {
            return None;
        }
        let begin = self.swept();
        let time = (ahead - begin).max(0.0) + STEP_SECONDS;
        let speed = distance([0.0; 3], self.velocity_at(begin));
        let fall = 0.5 * self.gravity.abs() * time * (time + STEP_SECONDS);
        let area = self.area.map_or(0.0, |shape| shape.extent().max(0.0));
        let wide = self.radius.max(0.0) + PROBE_RADIUS + BROAD_SLACK;
        Some((self.at(begin), speed * time + fall + area + wide))
    }

    /// Its velocity `t` seconds after its birth.
    fn velocity_at(&self, t: f32) -> [f32; 3] {
        let [x, y, z] = self.velocity;
        [x, y + self.gravity * (t - self.since).max(0.0), z]
    }

    /// How many seconds after its birth its swept steps reach.
    pub(crate) fn swept(&self) -> f32 {
        self.steps as f32 * STEP_SECONDS
    }

    /// Whether it has turned: its hit is its s1.f1 (`FUN_1406319e0`).
    pub(crate) fn has_turned(&self) -> bool {
        self.returner
            .as_ref()
            .is_some_and(|turning| turning.made > 0)
    }

    /// Whether what it meets of `group` turns it (`FUN_140631920`, `FUN_1407844d0`).
    pub(crate) fn turns_on(&self, group: i64) -> bool {
        self.returner
            .as_ref()
            .is_some_and(|turning| turning.made < turning.turns && turning.on & group != 0)
    }

    /// Where its distance turns it, at the end of its swept steps, and the normal there: against
    /// its way (`FUN_140631b40`); `None` while it does not.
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
    /// the end of its swept steps (`FUN_140785e70`, `FUN_1406319e0`). A walk ends at the turn,
    /// the rest of its step lost (`FUN_1408bd970`). The point is moved along the normal, and
    /// aimed once, straight on from there. A body it hit stays hit.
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
/// in the order they are handled.
pub(crate) fn contacts(
    step: &Step,
    flight: &Flight,
    targets: &[Target],
    blocks: &Blocks,
) -> Vec<Contact> {
    let mut met: Vec<Contact> = targets
        .iter()
        .filter(|target| may_meet(step, flight, target))
        .filter_map(|target| body_contact(step, flight, target))
        .collect();
    if flight.mask & TERRAIN_MASK != 0 {
        met.extend(block_contacts(step, blocks, flight.liquids));
    }
    let from = step.from;
    let order = |contact: &Contact| match &contact.met {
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

/// Whether `step` of `flight` passes near enough the body of `target` for [`body_contact`] to
/// find a contact: within the body's bounding ball about its feet, widened by the
/// flight's radius and the probe's. A target with no body meets nothing.
fn may_meet(step: &Step, flight: &Flight, target: &Target) -> bool {
    let Some(reach) = target.reach() else {
        return false;
    };
    let wide = reach + flight.radius.max(0.0) + PROBE_RADIUS + BROAD_SLACK;
    segment_gap(step.from, step.to, target.feet) <= wide
}

/// How far `point` lies from the segment from `from` to `to`.
fn segment_gap(from: [f32; 3], to: [f32; 3], point: [f32; 3]) -> f32 {
    let way = [0, 1, 2].map(|axis| to[axis] - from[axis]);
    let length = (0..3).map(|axis| way[axis] * way[axis]).sum::<f32>();
    let along = if length > 0.0 {
        let dot = (0..3).map(|axis| (point[axis] - from[axis]) * way[axis]);
        (dot.sum::<f32>() / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    distance(point, lerp(from, to, along))
}

/// The contact of `step` with the body of `target`, when `flight` meets it.
fn body_contact(step: &Step, flight: &Flight, target: &Target) -> Option<Contact> {
    let body = (target.body.as_ref())
        .filter(|body| body.meets(flight.mask & !TERRAIN_MASK, flight.group))?;
    let (point, normal) = if target.gap(step.from).is_some_and(|gap| gap <= PROBE_RADIUS) {
        let back = unit(step.velocity).map_or([0.0; 3], |way| way.map(|axis| -axis));
        (step.from, back)
    } else {
        // The first touch of each of its capsules and of its box, the earliest its contact.
        let at = |along: f32| lerp(step.from, step.to, along);
        let cores = target.cores().filter_map(|core| {
            let along = first_touch(|along| core.gap(at(along)) - flight.radius)?;
            let point = at(along);
            let near = core.nearest(point);
            let out = unit([0, 1, 2].map(|axis| point[axis] - near[axis]));
            Some((along, out.unwrap_or([0.0; 3])))
        });
        let aabb = body.aabb().and_then(|aabb| {
            let along = first_touch(|along| aabb.gap(target.feet, at(along)) - flight.radius)?;
            Some((along, aabb.normal(target.feet, at(along))))
        });
        let (along, normal) = cores.chain(aabb).min_by(|x, y| x.0.total_cmp(&y.0))?;
        (at(along), normal)
    };
    Some(Contact {
        point,
        normal,
        met: Met::Body {
            target: target.clone(),
            body: body.clone(),
        },
    })
}

/// The contacts of `step` with the blocks bullets meet, and the liquids too when `liquids`.
fn block_contacts(step: &Step, blocks: &Blocks, liquids: bool) -> Vec<Contact> {
    cells(step.from, step.to)
        .into_iter()
        .filter_map(|(cell, along, normal)| {
            let liquid = || liquids.then(|| blocks.liquid_block(cell)).flatten();
            let hardness = blocks.bullet_block(cell).or_else(liquid)?;
            Some(Contact {
                point: lerp(step.from, step.to, along),
                normal,
                met: Met::Block { cell, hardness },
            })
        })
        .collect()
}

/// Where the segment from `from` to `to` first enters a block bullets meet, and the normal of the
/// face it enters by (zero when `from`'s own cell is one): a throw's wall pull-back
/// (`FUN_1409004b0`, the same walk).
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

/// The cells of blocks bullets meet that the segment from `from` to `to` crosses, in order: a
/// teleport's way (`super::dash`).
pub(crate) fn crossed(from: [f32; 3], to: [f32; 3], blocks: &Blocks) -> Vec<BlockPos> {
    let cells = cells(from, to).into_iter().map(|(cell, ..)| cell);
    cells
        .filter(|cell| blocks.bullet_block(*cell).is_some())
        .collect()
}

/// The cells the segment from `from` to `to` crosses, in order. Each comes with the share of
/// the way at which it enters and the normal of the face it enters by, none for one entered
/// at 0. The start cell is first (an Amanatides-Woo walk, at most [`MAX_CELLS`]).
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
        // None on the step's start, a face it starts on (`FUN_1408ff800` takes an entry
        // only past 0, `FUN_1408ff650` zeroes the normal).
        if along > 0.0 {
            normal[axis] = if step[axis] > 0 { -1.0 } else { 1.0 };
        }
        out.push((pos(cell), along.max(0.0), normal));
        next[axis] += delta[axis];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ability_entities::{ShotHit, Touched};

    /// A flight of `radius` that meets every body group.
    fn flight(radius: f32) -> Flight {
        Flight {
            origin: [0.0; 3],
            velocity: [0.0; 3],
            gravity: 0.0,
            life: 1.0,
            mask: -1,
            group: -1,
            pierce: 0,
            area: None,
            radius,
            liquids: false,
            hit: ShotHit::Full,
            swing: None,
            touched: Touched::default(),
            steps: 0,
            since: 0.0,
            returner: None,
            held_turns: Vec::new(),
        }
    }

    /// The broad phase never leaves out a contact: over many steps near and through capsules,
    /// boxes and turned, scaled compound bodies, every one [`body_contact`] finds passes
    /// [`may_meet`], and most far ones do not.
    #[test]
    fn the_broad_phase_keeps_every_contact() {
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut unit = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 40) as f32 / (1u64 << 24) as f32
        };
        let part = |bone: &str, offset: [f32; 3], half: [f32; 3], radius: f32| Part {
            bone: bone.into(),
            pose: UNPOSED,
            offset,
            half,
            radius,
        };
        let shapes = [
            Shape::Capsule(Capsule::of_prefab(0.8, 1.8)),
            Shape::Capsule(Capsule::PLAYER),
            Shape::Capsule(Capsule::standing(1.0, 2.0)),
            Shape::Box(Aabb::of_prefab([2.0, 1.5, 3.0])),
            Shape::Compound(Arc::from(vec![
                part("a", [0.0, 40.0, 10.0], [0.0, 0.0, 1.5], 0.7),
                part("b", [30.0, 80.0, -20.0], [0.5, 1.0, 0.0], 1.2),
            ])),
        ];
        let (mut met, mut skipped) = (0, 0);
        for round in 0..40_000 {
            let shape = shapes[round % shapes.len()].clone();
            let feet = [unit() * 20.0 - 10.0, unit() * 6.0, unit() * 20.0 - 10.0];
            let target = Target {
                entity: EntityId(1),
                feet,
                yaw: unit() * 6.3,
                scale: 0.05 + unit() * 0.1,
                hostile: true,
                body: Some(Body {
                    shape,
                    group: 4,
                    mask: 208,
                }),
            };
            // Half the steps start near the body, half anywhere about it.
            let spread = if round % 2 == 0 { 6.0 } else { 30.0 };
            let off = [unit() - 0.5, unit() - 0.5, unit() - 0.5].map(|axis| axis * spread);
            let from = [0, 1, 2].map(|axis| feet[axis] + off[axis]);
            let length = unit() * 8.0;
            let way = unit_way(&mut unit);
            let to = [0, 1, 2].map(|axis| from[axis] + way[axis] * length);
            let step = Step {
                from,
                to,
                velocity: way,
            };
            let flight = flight(if round % 3 == 0 { 0.0 } else { unit() * 1.5 });
            let contact = body_contact(&step, &flight, &target).is_some();
            let near = may_meet(&step, &flight, &target);
            assert!(!contact || near, "{step:?} {target:?} {}", flight.radius);
            met += usize::from(contact);
            skipped += usize::from(!near);
        }
        assert!(met > 1_000, "{met} contacts");
        assert!(skipped > 10_000, "{skipped} left out");
    }

    /// A flight's ball leaves out no body its steps ahead meet, and most far ones.
    #[test]
    fn the_ball_keeps_every_contact() {
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut unit = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 40) as f32 / (1u64 << 24) as f32
        };
        let shapes = [
            Shape::Capsule(Capsule::of_prefab(0.8, 1.8)),
            Shape::Capsule(Capsule::standing(1.0, 2.0)),
            Shape::Box(Aabb::of_prefab([2.0, 1.5, 3.0])),
        ];
        let (mut met, mut skipped) = (0, 0);
        for round in 0..40_000 {
            let speed = unit() * 60.0;
            let mut flight = Flight {
                origin: [unit(), unit() * 4.0, unit()].map(|axis| axis * 5.0),
                velocity: unit_way(&mut unit).map(|axis| axis * speed),
                gravity: if round % 2 == 0 { 0.0 } else { -40.0 * unit() },
                life: 3.0,
                steps: (unit() * 60.0) as u32,
                ..flight(unit())
            };
            let ahead = flight.swept() + unit() * 0.1;
            let ball = flight.ball(ahead).unwrap();
            // Half the bodies about where the flight is, half anywhere about it.
            let spread = if round % 4 < 2 { 5.0 } else { 40.0 };
            let feet = [0, 1, 2].map(|axis| ball.0[axis] + (unit() - 0.5) * spread);
            let target = Target {
                entity: EntityId(1),
                feet,
                yaw: 0.0,
                scale: 1.0,
                hostile: true,
                body: Some(Body {
                    shape: shapes[round % shapes.len()].clone(),
                    group: 4,
                    mask: 208,
                }),
            };
            let near = target.body.as_ref().unwrap().may_meet(feet, ball);
            let mut touched = false;
            while let Some(step) = flight.next_step(ahead) {
                touched |= body_contact(&step, &flight, &target).is_some();
            }
            assert!(!touched || near, "{flight:?} {target:?}");
            met += usize::from(touched);
            skipped += usize::from(!near);
        }
        assert!(met > 1_000, "{met} contacts");
        assert!(skipped > 10_000, "{skipped} left out");
    }

    fn unit_way(unit: &mut impl FnMut() -> f32) -> [f32; 3] {
        loop {
            let way = [unit() * 2.0 - 1.0, unit() * 2.0 - 1.0, unit() * 2.0 - 1.0];
            if let Some(way) = super::unit(way) {
                return way;
            }
        }
    }
}

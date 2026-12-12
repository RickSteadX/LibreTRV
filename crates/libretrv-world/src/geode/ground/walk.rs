//! The cave's tree of room slots (G3, plan §2 G3 "Main path"): the [`Layout`] the walk, the spokes
//! and the branches lay, and the main path. Slots are (x, cy, z), cy 0 to 3; a step is a
//! [`Face`] (+x E, −x W, +z S, −z N, +y U, −y D). The main path leaves the entrance by +z and
//! never steps −z; each step is drawn from the row of the step before it (gap-2-5 §8), the +z
//! share of the other rows scaled by `airlock_scale`. A tier walks `rooms` rooms and takes its
//! airlock on the step out of that room when it is +z, else on a +z forced out of room
//! `force_at`; the last tier ends in a dead end instead (INFERRED).

use std::collections::{BTreeMap, HashMap};

use serde::Deserialize;

use super::CaveData;
use crate::delves::ground::Dice;
use crate::delves::ground::templates::Face;

/// cave_x.yaml `walk`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct WalkData {
    pub rows: BTreeMap<String, Row>,
    pub airlock_scale: f64,
    pub targets: Targets,
    pub src: String,
}

/// A row of the walk: the next step's weights after a step.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Row {
    pub to: BTreeMap<String, f64>,
    pub n: u32,
    pub src: String,
}

/// The walk's +z shares with the airlocks, for the share test.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Targets {
    pub z_after_z: f64,
    pub z_after_other: f64,
}

/// cave_x.yaml `tier`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct TierData {
    pub rooms: u32,
    pub force_at: u32,
    pub last: u8,
    pub end: Vec<String>,
    pub src: String,
}

/// The step a data key names: `+x`, `-x`, `+y`, `-y`, `+z` or `-z`.
#[must_use]
pub fn step_of(key: &str) -> Option<Face> {
    Some(match key {
        "+x" => Face::E,
        "-x" => Face::W,
        "+y" => Face::U,
        "-y" => Face::D,
        "+z" => Face::S,
        "-z" => Face::N,
        _ => return None,
    })
}

/// The data key of `step`.
#[must_use]
pub fn key_of(step: Face) -> &'static str {
    match step {
        Face::E => "+x",
        Face::W => "-x",
        Face::U => "+y",
        Face::D => "-y",
        Face::S => "+z",
        Face::N => "-z",
    }
}

/// `step` turned `turns` quarters (E → S → W → N).
#[must_use]
pub fn turn(step: Face, turns: u32) -> Face {
    (0..turns % 4).fold(step, |face, _| face.turned())
}

/// A room's role.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    /// The entrance.
    Entrance,
    /// On the main path.
    Main,
    /// On a spoke or its fork.
    Spoke,
    /// On a branch, before its end.
    Branch,
    /// An arm's last room.
    End,
}

impl Role {
    /// Its name in the sites.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Entrance => "entrance",
            Self::Main => "main",
            Self::Spoke => "spoke",
            Self::Branch => "branch",
            Self::End => "end",
        }
    }
}

/// A room slot of the tree.
#[derive(Clone, Debug, PartialEq)]
pub struct Room {
    /// Its slot.
    pub slot: [i32; 3],
    /// The faces its links open.
    pub faces: Vec<Face>,
    /// Its role.
    pub role: Role,
    /// Its tier.
    pub tier: u8,
    /// Whether it lies behind a branch sign.
    pub signed: bool,
    /// The step into it (none for the entrance).
    pub entered: Option<Face>,
    /// For the main path's last room: its kit's names.
    pub kits: Vec<String>,
}

/// An airlock: on the step `step` out of the room at `near`; a tier's (the far tier) or a
/// branch's (`None`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Airlock {
    /// The near room's slot.
    pub near: [i32; 3],
    /// The step.
    pub step: Face,
    /// The far tier, `None` for a branch's.
    pub tier: Option<u8>,
}

/// An arm off a room: a spoke, a spoke's fork or a branch.
#[derive(Clone, Debug, PartialEq)]
pub struct Arm {
    /// The room it leaves.
    pub from: usize,
    /// Its rooms in order, its end last.
    pub rooms: Vec<usize>,
    /// The steps into them.
    pub steps: Vec<Face>,
    /// Whether it is behind a sign.
    pub signed: bool,
}

/// The tree of a cave's rooms.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    /// The rooms, the entrance first, then the main path in order.
    pub rooms: Vec<Room>,
    /// Each slot's room.
    pub at: HashMap<[i32; 3], usize>,
    /// The airlocks.
    pub airlocks: Vec<Airlock>,
    /// The main path's steps, in order.
    pub steps: Vec<Face>,
    /// The main path's rooms, in order (the entrance first).
    pub main: Vec<usize>,
    /// The slot z where each tier from 2 begins.
    pub planes: Vec<i32>,
    /// The arms, in the order laid.
    pub arms: Vec<Arm>,
    /// The cy range.
    pub cy: [i32; 2],
}

impl Layout {
    /// Whether `slot` can take a room: free and within the cy range.
    #[must_use]
    pub fn open(&self, slot: [i32; 3]) -> bool {
        (self.cy[0]..=self.cy[1]).contains(&slot[1]) && !self.at.contains_key(&slot)
    }

    /// The z band of tier `tier`, inclusive.
    #[must_use]
    pub fn band(&self, tier: u8) -> [i32; 2] {
        let k = usize::from(tier);
        let low = k
            .checked_sub(2)
            .and_then(|i| self.planes.get(i))
            .copied()
            .unwrap_or(i32::MIN);
        let high = k
            .checked_sub(1)
            .and_then(|i| self.planes.get(i))
            .map_or(i32::MAX, |z| z - 1);
        [low, high]
    }

    /// Lays a room of `role` and `tier` at `slot`, linked to room `from` by `step` when given.
    pub fn add(
        &mut self,
        slot: [i32; 3],
        role: Role,
        tier: u8,
        from: Option<(usize, Face)>,
    ) -> usize {
        let k = self.rooms.len();
        self.rooms.push(Room {
            slot,
            faces: Vec::new(),
            role,
            tier,
            signed: false,
            entered: from.map(|(_, step)| step),
            kits: Vec::new(),
        });
        self.at.insert(slot, k);
        if let Some((from, step)) = from {
            self.rooms[from].faces.push(step);
            self.rooms[k].faces.push(step.opposite());
        }
        k
    }
}

/// The slot one `step` from `slot`.
#[must_use]
pub fn next(slot: [i32; 3], step: Face) -> [i32; 3] {
    let d = step.step();
    [slot[0] + d[0], slot[1] + d[1], slot[2] + d[2]]
}

/// A step drawn from `data`'s row for `previous` in the frame turned `turns` quarters (the main
/// path's frame is 0), among the steps `allowed` takes; the +z share of a non-+z row scaled by
/// `scale`. `None` when none is allowed.
pub fn draw(
    data: &CaveData,
    previous: Face,
    turns: u32,
    scale: f64,
    allowed: &impl Fn(Face) -> bool,
    dice: &mut Dice,
) -> Option<Face> {
    let back = (4 - turns % 4) % 4;
    let row = data.walk.rows.get(key_of(turn(previous, back)))?;
    let options: Vec<(Face, f64)> = (row.to.iter())
        .filter_map(|(key, &weight)| {
            let step = step_of(key)?;
            let weight = if step == Face::S && previous != turn(Face::S, turns) {
                weight * scale
            } else {
                weight
            };
            let step = turn(step, turns);
            allowed(step).then_some((step, weight))
        })
        .collect();
    dice.weighted(&options).map(|k| options[k].0)
}

/// Lays the entrance and the main path.
pub fn main_path(layout: &mut Layout, data: &CaveData, dice: &mut Dice) {
    let entrance = layout.add(data.entrance.slot, Role::Entrance, 1, None);
    layout.main.push(entrance);
    let rule = &data.tier;
    let (mut here, mut tier, mut count, mut step) = (entrance, 1u8, 1u32, Face::S);
    loop {
        let slot = next(layout.rooms[here].slot, step);
        layout.steps.push(step);
        let airlock = step == Face::S && count >= rule.rooms;
        if airlock && tier >= rule.last {
            let end = layout.add(slot, Role::End, tier, Some((here, step)));
            layout.rooms[end].kits = rule.end.clone();
            layout.main.push(end);
            return;
        }
        if airlock {
            tier += 1;
            count = 0;
            layout.planes.push(slot[2]);
            layout.airlocks.push(Airlock {
                near: layout.rooms[here].slot,
                step,
                tier: Some(tier),
            });
        }
        here = layout.add(slot, Role::Main, tier, Some((here, step)));
        layout.main.push(here);
        count += 1;
        step = if count >= rule.force_at {
            Face::S
        } else {
            let from = layout.rooms[here].slot;
            let allowed = |s: Face| s != Face::N && layout.open(next(from, s));
            draw(data, step, 0, data.walk.airlock_scale, &allowed, dice).unwrap_or(Face::S)
        };
    }
}

/// The rooms of an arm from room `from`: its first step `first`, at most `length` rooms (the last
/// its end), the later steps drawn from the walk's rows turned to `first` and never against it,
/// within tier `tier`'s band; `role` for its rooms before the end, `signed` behind a sign. `None`
/// when the first slot is taken.
#[allow(clippy::too_many_arguments)]
pub fn arm(
    layout: &mut Layout,
    data: &CaveData,
    from: usize,
    first: Face,
    length: u32,
    role: Role,
    tier: u8,
    signed: bool,
    dice: &mut Dice,
) -> Option<Vec<usize>> {
    let [low, high] = layout.band(tier);
    let fits =
        |layout: &Layout, slot: [i32; 3]| layout.open(slot) && (low..=high).contains(&slot[2]);
    if !fits(layout, next(layout.rooms[from].slot, first)) {
        return None;
    }
    let turns = (0..4).find(|&t| turn(Face::S, t) == first).unwrap_or(0);
    let mut rooms = Vec::new();
    let mut steps = Vec::new();
    let (mut here, mut step) = (from, first);
    for k in 1..=length.max(1) {
        let slot = next(layout.rooms[here].slot, step);
        here = layout.add(slot, role, tier, Some((here, step)));
        layout.rooms[here].signed = signed;
        rooms.push(here);
        steps.push(step);
        if k == length {
            break;
        }
        let at = layout.rooms[here].slot;
        let allowed = |s: Face| s != first.opposite() && fits(layout, next(at, s));
        match draw(data, step, turns, 1.0, &allowed, dice) {
            Some(drawn) => step = drawn,
            None => break,
        }
    }
    if let Some(&end) = rooms.last() {
        layout.rooms[end].role = Role::End;
    }
    layout.arms.push(Arm {
        from,
        rooms: rooms.clone(),
        steps,
        signed,
    });
    Some(rooms)
}

/// The tree of cave `data`'s rooms grown from `seed` (its draws the ground's first).
#[must_use]
pub fn layout(data: &CaveData, seed: u64) -> Layout {
    let mut layout = Layout {
        cy: data.rooms_cy.range,
        ..Layout::default()
    };
    let mut dice = Dice::new(seed);
    main_path(&mut layout, data, &mut dice);
    super::spokes::lay(&mut layout, data, &mut dice);
    super::branches::lay(&mut layout, data, &mut dice);
    layout
}

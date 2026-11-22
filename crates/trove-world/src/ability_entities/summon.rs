//! A summon's release (a 0x16E with its 0x146, Ice Crash's): at its end the authority summons its
//! f0 entities of the 0x146's prefab, each at a point that is climbed and raised (FACT
//! `FUN_14079f270`, the note's section 4.2), as `Sim::summon` does at the hand-off.
//!
//! The point: with f17 and a target that is not exactly 0, the target clamped about the caster's
//! feet on the ground plane (`FUN_14079e690`), kept with its own y from [`NEAREST`] to f1 blocks
//! out, else moved to [`NEAREST`] or f1 blocks out at the caster's y. With f17 and a zero target,
//! the spread's left end, carried from one entity to the next as the exe climbs it in place.
//! Without f17, the spread: its centre the caster + f1 × the aim's direction, its ends f3/2 to
//! either side, their y floored, the points evenly from end to end, the centre for one. Ours,
//! where the exe divides by 0: a direction of no length spreads nothing and leaves the caster's x
//! and z, and a target on the caster's feet moves along the direction, else the caster's facing;
//! a non-finite aim counts as none. No aim at all is a zero target and direction (INFERRED).
//!
//! The climb (`FUN_14079e7c0`): a block up while the point's cell holds a block, at most
//! [`CLIMB_STEPS`], then f15 up, or [`CEILING_GAP`] below the first ceiling on the way; for an f15
//! of 0 or less, onto the first floor from [`DROP_FROM`] above down to [`DROP_TO`] below. What the
//! exe's ray meets is UNKNOWN; ours: the cells a body collides with, the point's own not counted.
//!
//! Each entity is born there with the collision mask [`TERRAIN_MASK`] whatever its prefab says
//! (FACT), its caster's team, with f19 its caster's scale (`Sim::scale_of`), the stats its 0x146
//! f7 lists ([`super::InheritedStats`]), and facing its caster's yaw (INFERRED from the icicle:
//! of 33 official ones none faced 0 and 24 were within 5° of the caster's latest SetInput yaw),
//! with no parent and no velocity, and with f8 armed with its caster's shown weapon
//! ([`super::MinionView::armed`], dressed by the host). Not built: the model from the caster's
//! costume (step 10's rig), and the copy of the owner's collision group, for which the ice mage's
//! icicle has no 0x0A.

use std::sync::Arc;
use std::time::Instant;

use tracing::debug;
use trove_content::tables::{Summon, UseKind};

use super::{EntitySpawn, MAX_ENTITIES, TERRAIN_MASK, lerp, unit};
use crate::abilities::{Aim, Release};
use crate::events::Outgoing;
use crate::geom::BlockPos;
use crate::instance::Sim;
use crate::motion::{Blocks, Terrain};

/// The least distance of a summon's point from its caster on the ground plane, in blocks (FACT
/// `FUN_14079e690`).
pub(crate) const NEAREST: f32 = 1.0;

/// The most blocks the climb steps up through: its counter starts at 10 and is taken down before
/// each test (FACT `FUN_14079e7c0`).
pub(crate) const CLIMB_STEPS: u32 = 9;

/// How far below the face of a ceiling the climb leaves the point, in blocks (FACT
/// `FUN_14079e7c0`: the hit point − (0, 1, 0)).
pub(crate) const CEILING_GAP: f32 = 1.0;

/// For an f15 of 0 or less, how far above the point the climb's ray down starts, in blocks (FACT
/// `FUN_14079e7c0`).
pub(crate) const DROP_FROM: f32 = 4.0;

/// For an f15 of 0 or less, how far below the point that ray ends, in blocks (FACT
/// `FUN_14079e7c0`).
pub(crate) const DROP_TO: f32 = 1.0;

impl Sim {
    /// The release `release` at `now` over `blocks` (module docs): what the players are told of
    /// each entity it summons and of what those spawn and hit; nothing for an ability that is no
    /// summon with a 0x146, or a caster that is gone.
    pub(crate) fn summon(
        &mut self,
        blocks: &Blocks,
        release: Release,
        now: Instant,
    ) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let owner = release.owner;
        let ability = content.abilities.get(&release.path);
        let Some((UseKind::Summon(summon), Some(spawner))) =
            ability.map(|ability| (&ability.kind, &ability.spawner))
        else {
            debug!(%owner, "a release of no summon with a spawner; nothing summoned");
            return Vec::new();
        };
        let Some(feet) = self.at(owner, now) else {
            debug!(%owner, "a release of a caster that is gone; nothing summoned");
            return Vec::new();
        };
        // Ours: a non-finite aim counts as none.
        let finite = |a: &Aim| a.direction.iter().chain(&a.target).all(|v| v.is_finite());
        let (direction, target) = release
            .aim
            .filter(finite)
            .map_or(([0.0; 3], [0.0; 3]), |aim| (aim.direction, aim.target));
        let facing = self.yaw(owner).unwrap_or(0.0);
        let along = unit([direction[0], 0.0, direction[2]]);
        let fallback = along.unwrap_or([facing.sin(), 0.0, facing.cos()]);
        let spread = Spread::of(summon, feet, direction);
        let scale = summon.scale.then(|| self.scale_of(owner));
        let inherit = (!spawner.stats.is_empty()).then(|| spawner.stats.clone());
        // Ours: no more than an instance holds.
        let count = usize::try_from(summon.count).unwrap_or(0).min(MAX_ENTITIES);
        let mut point = spread.left;
        let mut events = Vec::new();
        for entity in 0..count {
            if !summon.use_target {
                point = spread.at(entity, count);
            } else if target.iter().any(|&axis| axis != 0.0) {
                point = clamp(summon.range, feet, target, fallback);
            }
            climb(&mut point, summon.height, blocks);
            let spawn = EntitySpawn {
                yaw: Some(facing),
                turn: spawner.turn,
                scale,
                armed: summon.weapon,
                mask: Some(TERRAIN_MASK),
                inherit: inherit.clone(),
                ..EntitySpawn::new(&spawner.prefab, point, owner)
            };
            events.extend(self.spawn_at(blocks, spawn, now, 0));
        }
        events
    }
}

/// A release's spread without f17 (module docs): its centre and its two ends.
struct Spread {
    centre: [f32; 3],
    left: [f32; 3],
    right: [f32; 3],
}

impl Spread {
    /// The spread of `summon` about `feet` along `direction`.
    fn of(summon: &Summon, feet: [f32; 3], direction: [f32; 3]) -> Self {
        let out = direction.map(|axis| summon.range * axis);
        let centre = [0, 1, 2].map(|axis| feet[axis] + out[axis]);
        let half = summon.width / 2.0;
        let side = unit([-out[2], 0.0, out[0]]).map_or([0.0; 3], |way| way.map(|axis| axis * half));
        let end = |sign: f32| {
            let [x, y, z] = centre;
            [x + sign * side[0], y.floor(), z + sign * side[2]]
        };
        Self {
            centre,
            left: end(-1.0),
            right: end(1.0),
        }
    }

    /// The point of the `entity`th of `count`.
    fn at(&self, entity: usize, count: usize) -> [f32; 3] {
        if count < 2 {
            return self.centre;
        }
        lerp(self.left, self.right, entity as f32 / (count - 1) as f32)
    }
}

/// `target` clamped about `feet` on the ground plane within `range` (FACT `FUN_14079e690`, module
/// docs), `fallback` the way for a target on the caster's feet (ours).
fn clamp(range: f32, feet: [f32; 3], target: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    let flat = [target[0] - feet[0], 0.0, target[2] - feet[2]];
    let squared = flat[0] * flat[0] + flat[2] * flat[2];
    let reach = if squared < NEAREST * NEAREST {
        NEAREST
    } else if squared <= range * range {
        return target;
    } else {
        range
    };
    let way = unit(flat).unwrap_or(fallback);
    [feet[0] + way[0] * reach, feet[1], feet[2] + way[2] * reach]
}

/// `point` climbed over `blocks` and raised by `height`, f15 (FACT `FUN_14079e7c0`, module docs).
fn climb(point: &mut [f32; 3], height: f32, blocks: &Blocks) {
    let (x, z) = (point[0].floor() as i32, point[2].floor() as i32);
    if height <= 0.0 {
        let (from, to) = (point[1] + DROP_FROM, point[1] - DROP_TO);
        let floor = (to.floor() as i32..from.floor() as i32)
            .rev()
            .find(|&y| blocks.solid([x, y, z]));
        if let Some(y) = floor {
            point[1] = (y + 1) as f32;
        }
        return;
    }
    for _ in 0..CLIMB_STEPS {
        if blocks
            .block_at(BlockPos::new(x, point[1].floor() as i32, z))
            .is_air()
        {
            break;
        }
        point[1] += 1.0;
    }
    let top = point[1] + height;
    // The cells above the point's own, as many as f15 spans; saturating: an in-range client target
    // keeps any y.
    let above = (point[1].floor() as i32).saturating_add(1);
    let ceiling = (above..=top.floor() as i32).find(|&y| blocks.solid([x, y, z]));
    point[1] = ceiling.map_or(top, |y| y as f32 - CEILING_GAP);
}

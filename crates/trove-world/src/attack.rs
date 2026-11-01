//! The blocks a player's attacks and its mount hit ([`crate::Registry::attack_blocks`]).
//!
//! The client damages blocks with its own attacks and sends nothing of it: a swing of the knight's
//! basic attack hit the blocks under its swing on the client (OBSERVED on the rig, 2026-10-27, gdb
//! on the block-damage manager), and in the official capture of 2026-10-26 the server sent 1,064
//! hits of the player's own attacks while the client sent 16 `DamageBlocks`, all of the block tool
//! (OBSERVED, counts only). The authority runs the same hits and tells every player
//! (`MAPDATA_BLOCK_DAMAGE` with the hitter, then the block change when one goes): the client
//! breaks a block its own prediction wears out at once, but puts it back 3 s later unless the
//! server's change came (FACT, `FUN_140524c60` keeps the old cell, `FUN_14044efc0` restores it
//! after the 3.0 s `FUN_14044eb10` sets). That is why a block broken by an attack came back
//! while troved simulated no attack on blocks.
//!
//! The attack's power and damage are its prefab's (`trove_content::tables::BlockAttacks`); the
//! blocks it reaches are this module's [`AttackReach`], troved's shapes, since the client's
//! (the melee component's hit volume, the projectile's flight) are not modelled:
//!
//! - a swing: the cells within [`crate::combat::SWING_REACH`] of the player on the ground plane,
//!   in [`crate::combat::SWING_ARC`] of its facing or within [`crate::combat::SWING_CLOSE`], from
//!   two below its feet to one above (INFERRED from the rig's swing, which hit the ground under
//!   the player);
//! - a swing or an ability whose ability has a melee volume in the install: the cells its
//!   [`crate::combat::MeleeReach`] meets, each a body a block wide and tall (a shape on a bone
//!   from two below the feet to one above, as a swing);
//! - a class ability: the same cells all around (ours);
//! - a shot: the first solid cell on its line within [`crate::combat::SHOT_RANGE`], where a
//!   projectile stops (FACT, `FUN_140785650` hits the one block it strikes); none when its origin
//!   lies farther than [`crate::combat::SHOT_ORIGIN_SLACK`] from the player, as for mobs;
//! - a trampling mount: the plants ([`block_kinds::PLANTS`]) within [`TRAMPLE_REACH`] of a
//!   mounted player, from one below its feet to two above, each a hit of [`TRAMPLE`] (OBSERVED:
//!   all 55 hits of power 1,000 of the capture came while the player rode, each of 1 on a plant
//!   standing within 3 blocks, kinds 8 and 34 among them, and each plant went).

use crate::block_kinds;
use crate::combat::{
    MeleeReach, SHOT_ORIGIN_SLACK, SHOT_RANGE, SWING_ARC, SWING_CLOSE, SWING_REACH,
};
use crate::geom::{BlockPos, Position};
use crate::wear::BlockTool;

/// A trampling mount's hit: power 1,000 and 1 a plant (OBSERVED, module docs).
pub const TRAMPLE: BlockTool = BlockTool {
    power: 1000,
    damage: 1,
    // UNKNOWN; ours, not mining's, so a lot's plants go only when its cornerstone is damageable.
    damage_type: 0,
};

/// How near a mounted player's feet a plant is trampled, on the ground plane, in blocks
/// (OBSERVED: the trampled plants' centres lay 0 to 3 blocks from the rider).
pub const TRAMPLE_REACH: f32 = 2.5;

/// The highest cell above the feet a melee shape on the attacker is looked for in (ours: the
/// install's tallest such shape, the knight's smash, is 1.9 tall).
const MELEE_TOP: f32 = 2.0;

/// The step along a shot's line, in blocks (ours: finer than a block, so no cell is skipped).
const SHOT_STEP: f32 = 0.1;

/// Which blocks a hit reaches (module docs).
#[derive(Debug, Clone, PartialEq)]
pub enum AttackReach {
    /// A swing facing `yaw` (radians, 0 faces +z, growing towards +x); all around without one.
    Swing {
        /// The facing.
        yaw: Option<f32>,
    },
    /// A class ability: all around.
    Around,
    /// A swing or an ability with its melee volume, facing `yaw` ([`crate::combat::MeleeReach`]).
    Melee {
        /// The facing.
        yaw: Option<f32>,
        /// What it reaches.
        reach: MeleeReach,
    },
    /// A shot from `origin` along `direction`.
    Shot {
        /// Where it starts.
        origin: [f32; 3],
        /// Which way it flies.
        direction: [f32; 3],
    },
    /// A mount trampling plants.
    Trample,
}

/// The cells `reach` hits for a player whose feet are at `feet`, in order of position (a shot's
/// one cell at most), given which cells hold a block (`solid`) and which are plants (`plant`).
pub fn cells(
    reach: &AttackReach,
    feet: Position,
    solid: impl Fn(BlockPos) -> bool,
    plant: impl Fn(BlockPos) -> bool,
) -> Vec<BlockPos> {
    match reach {
        AttackReach::Swing { yaw } => around(feet, SWING_REACH, -2..=1, |dx, dz| {
            let Some(yaw) = *yaw else {
                return true;
            };
            if dx.hypot(dz) <= SWING_CLOSE {
                return true;
            }
            let (sin, cos) = yaw.sin_cos();
            let angle = ((dx * sin + dz * cos) / dx.hypot(dz))
                .clamp(-1.0, 1.0)
                .acos();
            angle <= SWING_ARC
        })
        .into_iter()
        .filter(|&pos| solid(pos))
        .collect(),
        AttackReach::Melee { yaw, reach } => {
            // A cell is a body a block wide and tall standing on its floor; a shape on a bone
            // takes the swing's heights, one on the attacker its own.
            let span = if reach.sweep.is_some() {
                let (low, high) = reach.heights();
                #[allow(clippy::cast_possible_truncation)]
                let span = (low.floor() as i32 - 1).max(-8)..=(high.ceil() as i32).min(8);
                span
            } else if reach.on_bone {
                -2..=1
            } else {
                -2..=(MELEE_TOP as i32)
            };
            let at = [feet.x, feet.y, feet.z];
            let cells = around(feet, reach.radius() + 0.5, span, |_, _| true);
            cells
                .into_iter()
                .filter(|pos| {
                    #[allow(clippy::cast_precision_loss)]
                    let floor = [pos.x as f32 + 0.5, pos.y as f32, pos.z as f32 + 0.5];
                    reach.reaches(at, *yaw, floor, 0.5, 1.0)
                })
                .filter(|&pos| solid(pos))
                .collect()
        }
        AttackReach::Around => around(feet, SWING_REACH, -2..=1, |_, _| true)
            .into_iter()
            .filter(|&pos| solid(pos))
            .collect(),
        AttackReach::Shot { origin, direction } => {
            let [dx, dy, dz] = [origin[0] - feet.x, origin[1] - feet.y, origin[2] - feet.z];
            if (dx * dx + dy * dy + dz * dz).sqrt() > SHOT_ORIGIN_SLACK {
                return Vec::new();
            }
            shot(*origin, *direction, solid).into_iter().collect()
        }
        AttackReach::Trample => around(feet, TRAMPLE_REACH, -1..=2, |_, _| true)
            .into_iter()
            .filter(|&pos| plant(pos))
            .collect(),
    }
}

/// The cells whose centres lie within `reach` of `feet` on the ground plane and that `keep`
/// keeps (by the centre's offset), their heights `heights` around the feet's cell.
fn around(
    feet: Position,
    reach: f32,
    heights: std::ops::RangeInclusive<i32>,
    keep: impl Fn(f32, f32) -> bool,
) -> Vec<BlockPos> {
    if ![feet.x, feet.y, feet.z].iter().all(|v| v.is_finite()) {
        return Vec::new();
    }
    let span = reach.ceil() as i32 + 1;
    let [fx, fy, fz] = [feet.x, feet.y, feet.z].map(|v| v.floor() as i32);
    let mut out = Vec::new();
    for y in heights.map(|dy| fy + dy) {
        for z in fz - span..=fz + span {
            for x in fx - span..=fx + span {
                let (dx, dz) = (x as f32 + 0.5 - feet.x, z as f32 + 0.5 - feet.z);
                if dx.hypot(dz) <= reach && keep(dx, dz) {
                    out.push(BlockPos::new(x, y, z));
                }
            }
        }
    }
    out
}

/// The first solid cell on the line from `origin` along `direction` within [`SHOT_RANGE`].
fn shot(
    origin: [f32; 3],
    direction: [f32; 3],
    solid: impl Fn(BlockPos) -> bool,
) -> Option<BlockPos> {
    let length = direction.iter().map(|v| v * v).sum::<f32>().sqrt();
    if !(length.is_finite() && length > 0.0) || !origin.iter().all(|v| v.is_finite()) {
        return None;
    }
    let unit = direction.map(|v| v / length);
    let steps = (SHOT_RANGE / SHOT_STEP) as u32;
    let mut last = None;
    for step in 0..=steps {
        let t = step as f32 * SHOT_STEP;
        let [x, y, z] = [0, 1, 2].map(|i| (origin[i] + unit[i] * t).floor() as i32);
        let pos = BlockPos::new(x, y, z);
        if last == Some(pos) {
            continue;
        }
        last = Some(pos);
        if solid(pos) {
            return Some(pos);
        }
    }
    None
}

/// Whether a cell of `kind` is a plant a mount tramples ([`block_kinds::PLANTS`]; module docs).
#[must_use]
pub fn is_plant(kind: u16) -> bool {
    block_kinds::PLANTS.contains(&kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ground(pos: BlockPos) -> bool {
        pos.y <= 9
    }

    #[test]
    fn a_swing_hits_the_ground_before_the_player() {
        // Feet on the ground at y 10, facing +z.
        let feet = Position::new(0.5, 10.0, 0.5);
        let hit = cells(&AttackReach::Swing { yaw: Some(0.0) }, feet, ground, |_| {
            false
        });
        assert!(!hit.is_empty());
        assert!(hit.iter().all(|pos| pos.y == 8 || pos.y == 9));
        // In front (+z) and close by, never far behind.
        assert!(hit.contains(&BlockPos::new(0, 9, 2)));
        assert!(hit.contains(&BlockPos::new(0, 9, 0)));
        assert!(!hit.contains(&BlockPos::new(0, 9, -2)));
        assert!(
            hit.iter()
                .all(|pos| (pos.z as f32 + 0.5 - 0.5).abs() <= SWING_REACH)
        );
        // All around without a facing, and as an ability.
        let all = cells(&AttackReach::Swing { yaw: None }, feet, ground, |_| false);
        assert!(all.contains(&BlockPos::new(0, 9, -2)));
        assert_eq!(cells(&AttackReach::Around, feet, ground, |_| false), all);
        // Nothing solid, nothing hit.
        assert!(cells(&AttackReach::Around, feet, |_| false, |_| true).is_empty());
    }

    #[test]
    fn a_melee_volume_hits_the_cells_it_meets() {
        use trove_content::tables::MeleeShape;
        let feet = Position::new(0.5, 10.0, 0.5);
        // The knight's smash, a wedge on the knight facing +z: 4 ahead, 4 aside at its end.
        let smash = MeleeReach {
            shape: MeleeShape::Wedge {
                near: 0.5,
                far: 4.0,
                length: 4.0,
                height: 1.9,
            },
            on_bone: false,
            sweep: None,
        };
        let all = |_: BlockPos| true;
        let hit = cells(
            &AttackReach::Melee {
                yaw: Some(0.0),
                reach: smash,
            },
            feet,
            all,
            |_| false,
        );
        // The ground under it and the cells up to its height, ahead and not behind.
        assert!(hit.contains(&BlockPos::new(0, 9, 3)));
        assert!(hit.contains(&BlockPos::new(3, 11, 4)));
        assert!(
            !hit.contains(&BlockPos::new(0, 8, 2)),
            "below the ground's top"
        );
        assert!(!hit.contains(&BlockPos::new(0, 12, 2)), "above its height");
        assert!(!hit.contains(&BlockPos::new(0, 9, -2)), "behind");
        assert!(!hit.contains(&BlockPos::new(0, 9, 6)), "beyond its length");
        // The knight's swing, a capsule on its hand, sweeps the swing's heights and arc.
        let swing = MeleeReach {
            shape: MeleeShape::Lengthwise {
                radius: 0.4,
                length: 2.45,
            },
            on_bone: true,
            sweep: None,
        };
        let hit = cells(
            &AttackReach::Melee {
                yaw: Some(0.0),
                reach: swing,
            },
            feet,
            ground,
            |_| false,
        );
        assert!(hit.contains(&BlockPos::new(0, 9, 3)) && hit.contains(&BlockPos::new(0, 8, 0)));
        assert!(!hit.contains(&BlockPos::new(0, 9, -3)));
        assert!(hit.iter().all(|pos| pos.y == 8 || pos.y == 9));
    }

    #[test]
    fn a_shot_hits_the_first_block_on_its_line() {
        let wall = |pos: BlockPos| pos.z >= 5;
        let feet = Position::new(0.5, 10.0, 0.5);
        let hit = cells(
            &AttackReach::Shot {
                origin: [0.5, 11.0, 0.5],
                direction: [0.0, 0.0, 2.0],
            },
            feet,
            wall,
            |_| false,
        );
        assert_eq!(hit, [BlockPos::new(0, 11, 5)]);
        // From an origin far from the shooter: nothing.
        let elsewhere = AttackReach::Shot {
            origin: [0.5, 11.0, 4.0 + SHOT_ORIGIN_SLACK],
            direction: [0.0, 0.0, 1.0],
        };
        assert!(cells(&elsewhere, feet, wall, |_| false).is_empty());
        // Out of range, or no direction: nothing.
        let far = |pos: BlockPos| pos.z >= 40;
        let shot = AttackReach::Shot {
            origin: [0.5, 11.0, 0.5],
            direction: [0.0, 0.0, 1.0],
        };
        assert!(cells(&shot, feet, far, |_| false).is_empty());
        let still = AttackReach::Shot {
            origin: [0.5, 11.0, 0.5],
            direction: [0.0; 3],
        };
        assert!(cells(&still, feet, wall, |_| false).is_empty());
    }

    #[test]
    fn a_mount_tramples_the_plants_near_its_feet() {
        let feet = Position::new(0.5, 10.0, 0.5);
        let plant = |pos: BlockPos| pos.y == 10 && (pos.x == 1 || pos.x == 5);
        let hit = cells(&AttackReach::Trample, feet, |_| true, plant);
        assert!(hit.contains(&BlockPos::new(1, 10, 0)));
        assert!(hit.iter().all(|pos| pos.x == 1), "{hit:?}");
        assert!(is_plant(8) && is_plant(34));
        assert!(is_plant(9) && is_plant(62) && is_plant(63) && is_plant(106));
        assert!(!is_plant(0) && !is_plant(1) && !is_plant(2));
        // The boat booster is as soft as a plant and no plant; the plant of 64 is harder.
        assert!(!is_plant(173) && !is_plant(64));
        assert_eq!(block_kinds::hardness(173, 0), block_kinds::PLANT_HARDNESS);
    }
}

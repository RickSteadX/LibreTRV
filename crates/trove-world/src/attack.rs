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
//! - a rider's block converter (`trove_content::tables::BlockConverter`, not ours): the cells its
//!   filter takes ([`converts`]) that its shape overlapped, every period, on the way the rider
//!   came since its last update, for the official server ran it each 1/60 s and a client tells
//!   where it is 5 times a second (OBSERVED: all 55 hits of power 1,000 of the capture came
//!   while the player rode, each of 1 on a plant, and each plant went).

use std::collections::BTreeSet;

use trove_content::tables::{BlockConverter, BlockPart};

use crate::ability_entities::cells::{shape_cells, turned};
use crate::block_kinds;
use crate::combat::{
    MeleeReach, SHOT_ORIGIN_SLACK, SHOT_RANGE, SWING_ARC, SWING_CLOSE, SWING_REACH,
};
use crate::geom::{BlockPos, Position};
use crate::wear::BlockTool;

/// A rider's block converter's hit of `power` (tuning.yaml's `wear.trample_power`): the block's
/// whole health (INFERRED: a `Destroyer` destroys; plants hold 1, OBSERVED).
#[must_use]
pub fn converter_tool(power: u32) -> BlockTool {
    BlockTool {
        power,
        damage: u32::MAX,
        // UNKNOWN; ours, not mining's, so a lot's plants go only when its cornerstone is damageable.
        damage_type: 0,
    }
}

/// The highest cell above the feet a melee shape on the attacker is looked for in (ours: the
/// install's tallest such shape, the knight's smash, is 1.9 tall).
const MELEE_TOP: f32 = 2.0;

/// The step along a shot's line, in blocks (ours: finer than a block, so no cell is skipped).
const SHOT_STEP: f32 = 0.1;

/// The most seconds of a rider's way one update walks at its converter's period (ours).
const LONGEST_WALK: f32 = 1.0;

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
    /// A rider's block converter, for a rider come from `from` in the last `seconds`.
    Converter {
        /// What it wears, and where.
        converter: BlockConverter,
        /// Where the rider was.
        from: Position,
        /// How long it took to come from there.
        seconds: f32,
        /// The rider's facing.
        yaw: f32,
    },
}

/// The cells `reach` hits for a player whose feet are at `feet`, in order of position (a shot's
/// one cell at most), given which cells hold a block (`solid`) and which the reach's converter
/// takes (`taken`).
pub fn cells(
    reach: &AttackReach,
    feet: Position,
    solid: impl Fn(BlockPos) -> bool,
    taken: impl Fn(BlockPos) -> bool,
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
        AttackReach::Converter {
            converter,
            from,
            seconds,
            yaw,
        } => walked(converter, *from, feet, *seconds, *yaw)
            .into_iter()
            .filter(|&pos| taken(pos))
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

/// The cells `converter`'s shape overlaps at each of its periods in `seconds` on the way from
/// `from` to `to` (at least at `to`). The periods are at most [`LONGEST_WALK`]'s, so a client's
/// stall costs one update no more than that, spread thinner along its way.
fn walked(
    converter: &BlockConverter,
    from: Position,
    to: Position,
    seconds: f32,
    yaw: f32,
) -> BTreeSet<BlockPos> {
    let mut cells = BTreeSet::new();
    let [from, to] = [from, to].map(|at| [at.x, at.y, at.z]);
    if !from.iter().chain(&to).all(|v| v.is_finite()) {
        return cells;
    }
    let steps = (seconds.min(LONGEST_WALK) / converter.period)
        .ceil()
        .max(1.0) as u32;
    let offset = turned(converter.offset, yaw);
    for step in 1..=steps {
        let share = step as f32 / steps as f32;
        let anchor =
            [0, 1, 2].map(|axis| from[axis] + (to[axis] - from[axis]) * share + offset[axis]);
        cells.extend(shape_cells(converter.shape, anchor, yaw));
    }
    cells
}

/// Whether `converter` takes a block of `kind` whose cell holds the data word `data`: its hardness
/// in the range and none of the refused flags among the stored word's low bits, wire bits 29 to
/// 31 (INFERRED: every filter of the install refuses 2, on air and liquids too, which is
/// mining.md's per-cell protection, wire bit 30). The boat booster, as soft as a plant, is taken by
/// no converter (the owner's decision, 2026-10-27; ours: no filter tells it apart).
#[must_use]
pub fn converts(converter: &BlockConverter, kind: u16, data: u32) -> bool {
    filters((converter.hardness, converter.refused_flags), kind, data)
}

/// Whether a shaped hit's block part `part` takes a block of `kind` in a cell of `data`, as a
/// converter's filter does ([`converts`]).
#[must_use]
pub fn wears(part: &BlockPart, kind: u16, data: u32) -> bool {
    filters((part.hardness, part.refused_flags), kind, data)
}

/// Whether a filter of hardness `low` to `high` refusing `refused_flags` takes a block of `kind`
/// in a cell of `data` ([`converts`]).
fn filters(([low, high], refused_flags): ([u32; 2], u32), kind: u16, data: u32) -> bool {
    (low..=high).contains(&block_kinds::hardness(kind, block_kinds::variant(data)))
        && data >> 29 & refused_flags == 0
        && kind != block_kinds::BOAT_BOOSTER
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
    fn a_converter_takes_what_its_shape_overlaps_on_the_way_the_rider_came() {
        use trove_content::tables::MeleeShape;
        // A box a block wide and tall, from the feet up, every 0.1 s; 2 blocks in 0.2 s.
        let converter = BlockConverter {
            hardness: [100, 100],
            refused_flags: 2,
            shape: MeleeShape::Box { size: [1.0; 3] },
            offset: [0.0, 0.5, 0.0],
            period: 0.1,
        };
        let walk = |seconds| AttackReach::Converter {
            converter,
            from: Position::new(0.5, 10.0, 0.5),
            seconds,
            yaw: 0.0,
        };
        let feet = Position::new(2.5, 10.0, 0.5);
        let at = |x| BlockPos::new(x, 10, 0);
        // On the way, and not beside it, under it or over it; without a time, at its feet alone.
        assert_eq!(cells(&walk(0.2), feet, |_| true, |_| true), [at(1), at(2)]);
        assert_eq!(cells(&walk(0.0), feet, |_| true, |_| true), [at(2)]);
        // Its filter: the hardness range, the refused flag, the boat booster.
        assert!(converts(&converter, 8, 0) && converts(&converter, 34, 0));
        assert!(!converts(&converter, 1, 0), "harder");
        assert!(!converts(&converter, 8, 1 << 30), "protected");
        assert!(!converts(&converter, block_kinds::BOAT_BOOSTER, 0));
        let harder_only = BlockConverter {
            hardness: [101, 500],
            ..converter
        };
        assert!(!converts(&harder_only, 8, 0) && converts(&harder_only, 1, 0));
    }
}

//! The cells an explosion's block pass takes and what each takes (FACT `FUN_1407d9720`,
//! `FUN_140584240`, `FUN_1407f2fa0`; docs/research/strikes.md sections 2 and 3). A sphere's shape
//! lies about the explosion plus its offset, turned with it (`FUN_1406d2890`); a capsule is the
//! segment from there along its f2, its radius about it: a kind 3 straight up at any yaw (a −90°
//! turn about x, `FUN_14010e010`; to a float's rounding), a kind 4 ahead (`FUN_14058a870`). A cell
//! is taken when its unit box lies within the radius (ours: every block a unit box, against the
//! type's own at `FUN_140921c60`), and keeps its falloff above 0, measured from the explosion
//! itself: keep the orders below, which decide a cell on a rounding boundary.

use trove_content::tables::MeleeShape;

use super::{MAX_BLAST_CELLS, distance};
use crate::geom::BlockPos;

/// An offset from something facing +z, turned as that thing is at `yaw` (`Sim::thrown`'s turn).
pub(crate) fn turned([x, y, z]: [f32; 3], yaw: f32) -> [f32; 3] {
    let (sin, cos) = yaw.sin_cos();
    [x * cos + z * sin, y, z * cos - x * sin]
}

/// The gap from `point` to the unit box at `low` along each axis.
fn gaps(point: [f32; 3], low: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|axis| {
        let (at, from) = (point[axis], low[axis]);
        if at < from {
            at - from
        } else if at > from + 1.0 {
            at - (from + 1.0)
        } else {
            0.0
        }
    })
}

/// The point of the segment from `start` along `way` nearest the centre of the unit box at `low`
/// (FACT `FUN_14058a870`: one of no length stays at its start).
fn nearest_on(start: [f32; 3], way: [f32; 3], low: [f32; 3]) -> [f32; 3] {
    let [cx, cy, cz] = [0, 1, 2].map(|axis| low[axis] + 0.5 - start[axis]);
    let along = (cz * way[2] + cy * way[1] + cx * way[0])
        / (way[2] * way[2] + way[1] * way[1] + way[0] * way[0]);
    let t = if along <= 0.0 {
        0.0
    } else if along < 1.0 {
        along
    } else {
        1.0
    };
    [0, 1, 2].map(|axis| t * way[axis] + start[axis])
}

/// Whether `shape`, its anchor at `anchor` facing `yaw`, overlaps the unit box at `low`: a sphere or
/// a capsule as [`blast_cells`] takes it, a box about its anchor along the world's axes (INFERRED;
/// the exe has no such test, module docs of `trove_content::tables::converter`), a wedge where it
/// holds the cell's middle a block tall, as its hit meets a body of no radius (INFERRED: WIKI's
/// 3 × 6 of the Spike Stamp's 6 × 3 wedge, which a box rule gives only on the grid's lines; the
/// exe's walk of kind 5 is unread).
pub(crate) fn overlaps(shape: MeleeShape, anchor: [f32; 3], yaw: f32, low: [f32; 3]) -> bool {
    let (radius, way) = match shape {
        MeleeShape::Sphere { radius } => (radius, None),
        MeleeShape::Upright { radius, length } => (radius, Some([0.0, length, 0.0])),
        MeleeShape::Lengthwise { radius, length } => {
            (radius, Some(turned([0.0, 0.0, length], yaw)))
        }
        MeleeShape::Box { size } => {
            let meets = |axis: usize| {
                let half = size[axis] * 0.5;
                anchor[axis] - half < low[axis] + 1.0 && low[axis] < anchor[axis] + half
            };
            return meets(0) && meets(1) && meets(2);
        }
        MeleeShape::Wedge {
            near,
            far,
            length,
            height,
        } => {
            let [dx, dy, dz] = [0, 1, 2].map(|axis| low[axis] + 0.5 - anchor[axis]);
            let (sin, cos) = yaw.sin_cos();
            let (ahead, aside) = (dx * sin + dz * cos, dx * cos - dz * sin);
            let share = (ahead / length.max(f32::EPSILON)).clamp(0.0, 1.0);
            return (0.0..=length).contains(&ahead)
                && aside.abs() <= near + (far - near) * share
                && dy - 0.5 <= height
                && dy + 0.5 >= 0.0;
        }
    };
    takes(anchor, radius, way, low)
}

/// The cells `shape` overlaps ([`overlaps`]), its anchor at `anchor` facing `yaw`.
pub(crate) fn shape_cells(shape: MeleeShape, anchor: [f32; 3], yaw: f32) -> Vec<BlockPos> {
    let reach = crate::combat::bound(&shape);
    let [low, high] = [-reach, reach].map(|by| anchor.map(|v| (v + by).floor() as i32));
    let mut cells = Vec::new();
    for y in low[1]..=high[1] {
        for z in low[2]..=high[2] {
            for x in low[0]..=high[0] {
                if overlaps(shape, anchor, yaw, [x as f32, y as f32, z as f32]) {
                    cells.push(BlockPos::new(x, y, z));
                }
            }
        }
    }
    cells
}

/// Whether a sphere of `radius` about `start`, or the capsule along `way` from it, takes the unit
/// box at `low` (FACT `FUN_1409116c0`, `FUN_14058a870`, which sum the other way round).
fn takes(start: [f32; 3], radius: f32, way: Option<[f32; 3]>, low: [f32; 3]) -> bool {
    let squared = if let Some(way) = way {
        let [x, y, z] = gaps(nearest_on(start, way, low), low);
        z * z + y * y + x * x
    } else {
        let [x, y, z] = gaps(start, low);
        x * x + y * y + z * z
    };
    squared <= radius * radius
}

/// The cells of `shape`, offset by `offset`, of an explosion at `at` facing `yaw`, with block
/// damage `damage`, each with its amount above 0, walked y, x, z (module docs): none for another
/// shape, which has no R, or a box ±1 of [`MAX_BLAST_CELLS`] or more.
pub(super) fn blast_cells(
    at: [f32; 3],
    yaw: f32,
    (shape, offset): (MeleeShape, [f32; 3]),
    damage: u32,
) -> Vec<(BlockPos, u32)> {
    let (radius, length, along) = match shape {
        MeleeShape::Sphere { radius } => (radius, 0.0, None),
        MeleeShape::Upright { radius, length } => (radius, length, Some([0.0, length, 0.0])),
        MeleeShape::Lengthwise { radius, length } => {
            (radius, length, Some(turned([0.0, 0.0, length], yaw)))
        }
        MeleeShape::Box { .. } | MeleeShape::Wedge { .. } => return Vec::new(),
    };
    let offset = turned(offset, yaw);
    let off = (offset[2] * offset[2] + offset[1] * offset[1] + offset[0] * offset[0]).sqrt();
    let reach = length * 0.5 + radius + if radius <= off { radius } else { off };
    let centre = [0, 1, 2].map(|axis| at[axis] + offset[axis]);
    let from = [0, 1, 2].map(|axis| centre[axis] - offset[axis]);
    let end = [0, 1, 2].map(|axis| centre[axis] + along.map_or(0.0, |along| along[axis]));
    let way = along.map(|_| [0, 1, 2].map(|axis| end[axis] - centre[axis]));
    let low = [0, 1, 2].map(|axis| centre[axis].min(end[axis]) - radius);
    let high = [0, 1, 2].map(|axis| centre[axis].max(end[axis]) + radius);
    let first = low.map(|bound| (bound - 1.0).ceil() as i32);
    let last = high.map(|bound| (bound + 1.0).floor() as i32);
    let count: i64 = (0..3)
        .map(|axis| i64::from(last[axis]) - i64::from(first[axis]))
        .product();
    if count <= 0 || count >= MAX_BLAST_CELLS || distance(low, high) as i32 > 0x1000 {
        return Vec::new();
    }
    let mut cells = Vec::new();
    for y in first[1]..=last[1] {
        for x in first[0]..=last[0] {
            for z in first[2]..=last[2] {
                let cell = [x as f32, y as f32, z as f32];
                if !takes(centre, radius, way, cell) {
                    continue;
                }
                let [dx, dy, dz] = [0, 1, 2].map(|axis| from[axis] - (cell[axis] + 0.5));
                let d = (dz * dz + dy * dy + dx * dx).sqrt();
                let amount = ((1.0 - (1.0 / reach) * d) * damage as f32) as i64;
                if let Ok(amount @ 1..) = u32::try_from(amount) {
                    cells.push((BlockPos::new(x, y, z), amount));
                }
            }
        }
    }
    cells
}

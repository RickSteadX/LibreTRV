//! The exit markers and the god strike (D1a; gap-2-7 §2, gap-2-12 §4).
//!
//! A marker is a 5×5 square of path (kind 36) at the room point's y − 1, centred under the tag-15
//! cell: shade 15, bits 27-28 the exit's code. A side exit gets a 5-cell chevron pointing at it in
//! the family's shades; a down exit gets 4 dark corners instead. Every placement is repainted but
//! the lair's, which keeps its own square. On a Chromacycled tier the chevron and corner cells are
//! painted path (kind 175); on a NoChevrons tier the square takes ordinary path shades.
//!
//! Arms: the tuple is (apex, left inner, right inner, left outer, right outer), left being the
//! side on the exit's left looking along it from above (north for an exit east). It is read and
//! painted in the family's frame, so a mirrored placement swaps the arms as the capture shows
//! (gap-2-7 §2.2: 6 of 46 families differ only by a left/right swap).

use std::sync::Arc;

use libretrv_content::binfab::{self, Field, Object, Value};
use libretrv_content::kiwi::Cell;

use super::templates::{Face, Template};
use super::{ChevronData, Dice, GodStrikeData, Marker, Placement};
use crate::events::{BlockChange, Outgoing};
use crate::geom::BlockPos;
use crate::instance::Instance;

/// The square's half edge: dx and dz −2..=2.
const HALF: i32 = 2;
/// The dark corners of a down exit's square.
const CORNERS: [[i32; 2]; 4] = [[-2, -2], [2, -2], [-2, 2], [2, 2]];

/// The (dx, dz) of a family-frame exit through `face`: its unit step and the step on its left.
fn axes(face: Face) -> Option<([i32; 2], [i32; 2])> {
    let [ux, _, uz] = face.step();
    face.is_side().then_some(([ux, uz], [uz, -ux]))
}

/// The chevron's cells for an exit through `face`, (dx, dz) from the centre: apex, left inner,
/// right inner, left outer, right outer (gap-2-7 §2.2's table, by side).
#[must_use]
pub fn chevron(face: Face) -> Option<[[i32; 2]; 5]> {
    let ([ux, uz], [lx, lz]) = axes(face)?;
    Some([
        [ux, uz],
        [lx, lz],
        [-lx, -lz],
        [-ux + 2 * lx, -uz + 2 * lz],
        [-ux - 2 * lx, -uz - 2 * lz],
    ])
}

/// The shade of a path data word, `None` for a coloured path (a value past 15).
fn shade(data: u32) -> Option<u8> {
    let low = data & 0x00FF_FFFF;
    (low < 16).then_some(low as u8)
}

/// The chevron tuple `template`'s own square shows: the one side exit whose 5 chevron cells are
/// path of a shade other than 15, their shades by arm; `None` when no exit, or more than one,
/// shows one (the fallback rooms, down exits, and the families whose capture left it unclear).
pub(crate) fn tuple_of(template: &Template) -> Option<[u8; 5]> {
    let [x, y, z] = template.anchors_of(15).next()?;
    let at = |[dx, dz]: [i32; 2]| match template.cell([x + dx, y - 1, z + dz]) {
        Some((36, data)) => shade(data).filter(|&s| s != 15),
        _ => None,
    };
    let mut found = Face::SIDES.into_iter().filter_map(|face| {
        let cells = chevron(face)?;
        let shades: Vec<u8> = cells.iter().filter_map(|&d| at(d)).collect();
        <[u8; 5]>::try_from(shades).ok()
    });
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

/// A painted path cell's block-entity body: section {6: its prefab} (ours, the god strike's form).
#[must_use]
pub fn prefab_body(prefab: &str) -> Vec<u8> {
    binfab::encode_sections(&[Object {
        fields: vec![Field {
            number: 6,
            value: Value::Bytes(prefab.as_bytes()),
        }],
    }])
}

/// What a marker writes: cells and their bodies, in world cells.
pub(crate) type Painted = Vec<([i32; 3], Cell, Option<Arc<[u8]>>)>;

/// The marker of `placement`, whose exit is `exit`, as `marker` has it on its tier; `value` the
/// block's bits 27-28 value.
pub(crate) fn paint(
    placement: &Placement,
    exit: Face,
    marker: Marker,
    data: &ChevronData,
    dice: &mut Dice,
) -> Painted {
    let template = &placement.template;
    let Some([fx, fy, fz]) = template.anchors_of(15).next() else {
        return Vec::new();
    };
    let value = placement.value;
    // The family-frame exit, and the code its cells carry in the world.
    let local = placement.orient.face_from(exit);
    let bits = exit.dir().unwrap_or(value);
    let cell = |kind: u16, data: u32| Cell {
        kind,
        data,
        light: 0,
    };
    let world = |[dx, dz]: [i32; 2]| placement.world([fx + dx, fy - 1, fz + dz]);
    let square = (-HALF..=HALF).flat_map(|dz| (-HALF..=HALF).map(move |dx| [dx, dz]));
    let mut painted: Painted = Vec::with_capacity(25);
    if marker == Marker::NoChevrons {
        let ring = ring_shades(template, [fx, fy - 1, fz], data.plain_ring);
        for d in square {
            let shade = if ring.is_empty() {
                data.square_shade
            } else {
                ring[dice.below(ring.len() as u64) as usize]
            };
            painted.push((world(d), cell(36, (value << 27) | u32::from(shade)), None));
        }
        return painted;
    }
    for d in square {
        let word = (bits << 27) | u32::from(data.square_shade);
        painted.push((world(d), cell(36, word), None));
    }
    let marks: Vec<([i32; 2], u8)> = match chevron(local) {
        Some(cells) => {
            let tuple = template.chevron.unwrap_or(data.default_tuple);
            cells.into_iter().zip(tuple).collect()
        }
        None => {
            let weights: Vec<(u8, f64)> = (data.down_corners.iter())
                .map(|&(shade, count)| (shade, f64::from(count)))
                .collect();
            CORNERS
                .into_iter()
                .map(|d| (d, dice.weighted(&weights).map_or(5, |k| weights[k].0)))
                .collect()
        }
    };
    let body: Arc<[u8]> = prefab_body(&data.chroma_prefab).into();
    for (d, shade) in marks {
        let at = world(d);
        let (put, body) = if marker == Marker::Chroma {
            let word = data.chroma_data | (((bits + 3) % 4) << 27);
            (cell(data.chroma_kind, word), Some(Arc::clone(&body)))
        } else {
            (cell(36, (bits << 27) | u32::from(shade)), None)
        };
        match painted.iter_mut().find(|(p, ..)| *p == at) {
            Some(slot) => *slot = (at, put, body),
            None => painted.push((at, put, body)),
        }
    }
    painted
}

/// The plain path shades of `template` on the ring at Chebyshev radius `ring` around the
/// family-frame cell `centre`, at its height.
fn ring_shades(template: &Template, [cx, y, cz]: [i32; 3], [near, far]: [i32; 2]) -> Vec<u8> {
    let mut shades = Vec::new();
    for dz in -far..=far {
        for dx in -far..=far {
            if dx.abs().max(dz.abs()) < near {
                continue;
            }
            if let Some((36, data)) = template.cell([cx + dx, y, cz + dz])
                && let Some(s) = shade(data)
            {
                shades.push(s);
            }
        }
    }
    shades
}

/// The cell a god strike over the monolith at `pos` stands in: floor(pos + 0.5) (gap-2-12 §4).
#[must_use]
pub fn strike_cell(pos: [f32; 3]) -> [i32; 3] {
    pos.map(|v| (v + 0.5).floor() as i32)
}

/// Puts a god strike at `at` (a room's tag-15 cell, or [`strike_cell`] of a monolith) and tells
/// the players (gap-2-12 §4, OBSERVED): one change of kind 105, data bit 30, the light the cell had,
/// and the strike's block entity. It stays while the world is loaded (never removed, OBSERVED);
/// D3a calls it.
pub fn god_strike(instance: &mut Instance, at: [i32; 3], data: &GodStrikeData) -> Vec<Outgoing> {
    let pos = BlockPos::new(at[0], at[1], at[2]);
    let light = instance
        .blocks()
        .shown_cell(pos)
        .map_or(0, |cell| cell.light);
    let cell = Cell {
        kind: data.kind,
        data: data.data,
        light,
    };
    instance.transient.set(pos, cell);
    instance
        .set_bodies
        .set(pos, prefab_body(&data.prefab).into());
    let block = instance.block_at(pos);
    instance.tell_changes(vec![BlockChange { pos, block }], None)
}

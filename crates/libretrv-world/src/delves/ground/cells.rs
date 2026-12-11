//! The ground's cells (D1a; gap-1-4 §2, gap-2-12 §2-3 and §7-8, gap-2-7 §3-4): a column made of
//! the filler (stone below y 50, void air above), the region's placements in chain order (the later
//! write wins, with the bodies of its cells), their markers, and the light; the chunk word and byte; the block tier; the light of
//! a dug cell.

use libretrv_content::kiwi::{Anchor, Cell};

use super::{DelveGround, Region};
use crate::columns::{COLUMN_EDGE, COLUMN_HEIGHT, ColumnData};
use crate::error::WorldError;

/// The chunk word of a run whose first depth is `depth`: 16·t, t = min(t_max, floor(depth /
/// t_divisor)) (gap-2-12 §7; ours the divisor).
#[must_use]
pub fn tier_of(depth: u32, divisor: u32, max: u32) -> u8 {
    u8::try_from((depth / divisor.max(1)).min(max)).unwrap_or(u8::MAX)
}

/// The maximum health `base` of a block of a scaled kind at block tier `t` (FACT, gap-1-5 §10):
/// doubled t >> 1 times, then × 99 / 70 (integer) when t is odd.
#[must_use]
pub fn tiered_health(base: u32, t: u8) -> u32 {
    let doubled = u64::from(base) << (t >> 1);
    let scaled = if t % 2 == 1 {
        doubled * 99 / 70
    } else {
        doubled
    };
    u32::try_from(scaled).unwrap_or(u32::MAX)
}

/// The light words of cells a change turns to air, in the change's order (gap-2-12 §3, OBSERVED):
/// per nibble the largest of the six neighbours' less one, at least 0; a cell earlier in the same
/// change counts with its new word. `light_at` gives the world's light at a cell.
#[must_use]
pub fn dug_lights(dug: &[[i32; 3]], light_at: impl Fn([i32; 3]) -> u16) -> Vec<u16> {
    let mut lights: Vec<([i32; 3], u16)> = Vec::with_capacity(dug.len());
    for &[x, y, z] in dug {
        let around = [
            [x + 1, y, z],
            [x - 1, y, z],
            [x, y + 1, z],
            [x, y - 1, z],
            [x, y, z + 1],
            [x, y, z - 1],
        ];
        let mut word = 0u16;
        for p in around {
            let n = (lights.iter().rev())
                .find(|(q, _)| *q == p)
                .map_or_else(|| light_at(p), |&(_, l)| l);
            for shift in [0, 4, 8, 12] {
                let nibble = (n >> shift) & 0xF;
                let have = (word >> shift) & 0xF;
                let got = nibble.saturating_sub(1).max(have);
                word = (word & !(0xF << shift)) | (got << shift);
            }
        }
        lights.push(([x, y, z], word));
    }
    lights.into_iter().map(|(_, l)| l).collect()
}

/// Gives the cells of a change `cells` of `instance` that are air the light [`dug_lights`] gives
/// them, their neighbours' light the ground's own (a cell dug before counts as the block it was).
pub fn light_dug(instance: &crate::instance::Instance, cells: &mut [([i32; 3], Cell)]) {
    let terrain = instance.column_terrain();
    let ground = |[x, y, z]: [i32; 3]| {
        (terrain.and_then(|terrain| terrain.cell_at(crate::geom::BlockPos::new(x, y, z))))
            .map_or(0, |cell| cell.light)
    };
    let dug: Vec<[i32; 3]> = (cells.iter())
        .filter(|(_, cell)| cell.kind == 0)
        .map(|&(p, _)| p)
        .collect();
    let lights = dug_lights(&dug, ground);
    let air = cells.iter_mut().filter(|(_, cell)| cell.kind == 0);
    for ((_, cell), light) in air.zip(lights) {
        cell.light = light;
        cell.data = 0;
    }
}

/// The column of `ground` at `origin`.
pub(super) fn column(ground: &DelveGround, origin: [i32; 2]) -> Result<ColumnData, WorldError> {
    let edge = COLUMN_EDGE as usize;
    let height = COLUMN_HEIGHT as usize;
    let index = |x: usize, y: usize, z: usize| (y * edge + z) * edge + x;
    let [ox, oz] = origin;
    let marked = ground.is_origin_column(origin);
    let filler = &ground.data.filler;
    let void = if marked { 0 } else { filler.void_data };
    let mut cells = vec![Cell::default(); edge * edge * height];
    let mut written = vec![false; edge * edge * height];
    // Cells the dressing laid over air: the sky's reach under the blocks reads the rooms alone.
    let mut aired = vec![false; edge * edge * height];
    for y in 0..height {
        let stone = (y as i32) < filler.stone_below;
        for i in 0..edge * edge {
            cells[y * edge * edge + i] = if stone {
                Cell {
                    kind: filler.stone,
                    data: 0,
                    light: 0,
                }
            } else {
                Cell {
                    kind: 0,
                    data: void,
                    light: 0,
                }
            };
        }
    }
    let region = ground.region_at(ox);
    let dress = region.and_then(|region| region.dressing.as_ref());
    let own = dress.and_then(|dress| dress.columns.get(&origin));
    let mut anchors = Vec::new();
    let mut bodies: std::collections::BTreeMap<(usize, usize, i32), Vec<u8>> =
        std::collections::BTreeMap::new();
    if let Some(region) = region {
        for placement in region.near(origin) {
            let [px, py, pz] = placement.origin;
            for x in 0..edge {
                for z in 0..edge {
                    let (wx, wz) = (ox + x as i32, oz + z as i32);
                    if !(px - 1..=px + 64).contains(&wx) || !(pz - 1..=pz + 64).contains(&wz) {
                        continue;
                    }
                    let low = (py - 1).max(0);
                    let high = (py + 64).min(COLUMN_HEIGHT - 1);
                    for wy in low..=high {
                        if let Some(cell) = placement.cell_at([wx, wy, wz], &ground.data) {
                            let i = index(x, wy as usize, z);
                            cells[i] = cell;
                            written[i] = true;
                            // Its body goes with it; a later room's cell takes an earlier's.
                            match placement.body_at([wx, wy, wz]) {
                                Some(body) => {
                                    bodies.insert((x, z, wy), body.to_vec());
                                }
                                None if !bodies.is_empty() => {
                                    bodies.remove(&(x, z, wy));
                                }
                                None => {}
                            }
                        }
                    }
                }
            }
            anchors.extend(placement.anchors_in(origin));
        }
        // The dressing over the rooms, the markers over it.
        for (&[wx, wy, wz], (cell, body)) in own.iter().flat_map(|own| &own.cells) {
            let (x, z) = ((wx - ox) as usize, (wz - oz) as usize);
            if let Ok(y) = usize::try_from(wy)
                && y < height
            {
                aired[index(x, y, z)] = !cells[index(x, y, z)].is_solid();
                cells[index(x, y, z)] = *cell;
                written[index(x, y, z)] = true;
                if let Some(body) = body {
                    bodies.insert((x, z, wy), body.to_vec());
                }
            }
        }
        anchors.extend(own.iter().flat_map(|own| own.anchors.iter().copied()));
        for (&[wx, wy, wz], (cell, body)) in &region.marks {
            if (ox..ox + 16).contains(&wx) && (oz..oz + 16).contains(&wz) {
                let (x, z) = ((wx - ox) as usize, (wz - oz) as usize);
                if let Ok(y) = usize::try_from(wy)
                    && y < height
                {
                    cells[index(x, y, z)] = *cell;
                    written[index(x, y, z)] = true;
                    match body {
                        Some(body) => bodies.insert((x, z, wy), body.to_vec()),
                        None => bodies.remove(&(x, z, wy)),
                    };
                }
            }
        }
    }
    // Light: solid 0; air the templates write (the cave) as `covered`; void air the sky's while
    // nothing solid stands above it in its column.
    let sky = ground.data.cells.sky;
    let covered = ground.data.cells.covered;
    for x in 0..edge {
        for z in 0..edge {
            let mut open = true;
            for y in (0..height).rev() {
                let i = index(x, y, z);
                let p = [ox + x as i32, y as i32, oz + z as i32];
                let boxed = dress.is_some() && region.is_some_and(|region| region.boxed(p));
                let cell = &mut cells[i];
                cell.light = if boxed {
                    open &= aired[i] || !cell.is_solid();
                    if region.is_some_and(|region| region.marks.contains_key(&p)) {
                        0
                    } else {
                        own.map_or(0, |own| own.light_at(p))
                    }
                } else if cell.is_solid() {
                    open = false;
                    0
                } else if written[i] || !open {
                    covered
                } else {
                    sky
                };
            }
        }
    }
    let shell = if marked {
        &ground.shells[1]
    } else {
        &ground.shells[0]
    };
    // The colour and tint of the region's tier (the origin columns' that of region 0).
    let tinted = if ox < 0 { ground.region(0) } else { region };
    let parts = tinted
        .and_then(|region| region.dressing.as_ref())
        .map(|dress| move |k| dress.chunk(origin, k));
    let kept = crate::columns::Kept {
        chunk: parts
            .as_ref()
            .map(|parts| parts as &dyn Fn(usize) -> ([f32; 16], u32)),
        blank: Cell {
            kind: 0,
            data: void,
            light: 0,
        },
    };
    let mut column =
        ColumnData::generated_kept(origin, shell, &kept, |x, y, z| cells[index(x, y, z)])?;
    column.set_anchors(anchors);
    column.set_block_entities(bodies)?;
    Ok(column)
}

/// The one cell of `ground` at `p` ([`column`]'s, its light read from the region's column above).
pub(super) fn cell(ground: &DelveGround, p: [i32; 3]) -> Cell {
    let [x, y, z] = p;
    let filler = &ground.data.filler;
    let region = ground.region_at(x);
    let mut lit = None;
    if let Some(region) = region {
        if let Some((cell, _)) = region.marks.get(&p) {
            return *cell;
        }
        let dress = region.dressing.as_ref();
        lit = dress
            .filter(|_| region.boxed(p))
            .map(|dress| dress.light(p));
        if let Some((cell, _)) = dress.and_then(|dress| dress.cell(p)) {
            return Cell {
                light: lit.unwrap_or(0),
                ..*cell
            };
        }
        if let Some(cell) = region.written(p, &ground.data) {
            let light = match lit {
                Some(light) => light,
                None if cell.is_solid() => 0,
                None => ground.data.cells.covered,
            };
            return Cell { light, ..cell };
        }
    }
    if y < filler.stone_below {
        return Cell {
            kind: filler.stone,
            data: 0,
            light: 0,
        };
    }
    let data = if ground.is_origin_column(crate::columns::column_origin(x, z)) {
        0
    } else {
        filler.void_data
    };
    let covered = region.is_some_and(|region| region.solid_above(p, &ground.data));
    let light = if let Some(light) = lit {
        light
    } else if covered {
        ground.data.cells.covered
    } else {
        ground.data.cells.sky
    };
    Cell {
        kind: 0,
        data,
        light,
    }
}

/// The block-entity body the column at `p`'s cell carries, as [`column`] lays it: a marker's,
/// else the dressing's, else that of the last placement writing the cell; `None` for a cell with
/// none, the filler's among them.
pub(super) fn body(ground: &DelveGround, p: [i32; 3]) -> Option<std::sync::Arc<[u8]>> {
    let region = ground.region_at(p[0])?;
    let marked = region.marks.get(&p).and_then(|(_, body)| body.clone());
    let dressed = || region.dressing.as_ref()?.cell(p)?.1.clone();
    let written = || {
        let placements = region.placements.iter().rev();
        let mut writing =
            placements.filter(|placement| placement.cell_at(p, &ground.data).is_some());
        writing.next()?.body_at(p).cloned()
    };
    marked.or_else(dressed).or_else(written)
}

/// `anchor` as a column lists it: its tag zigzag-coded (gap-2-12 §1.1).
pub(super) fn listed(tag: u8, pos: [i32; 3]) -> Anchor {
    Anchor {
        tag: tag.wrapping_mul(2),
        pos,
    }
}

impl Region {
    /// The cell the region's placements write at `p`, the latest first.
    pub(super) fn written(&self, p: [i32; 3], data: &super::GroundData) -> Option<Cell> {
        (self.placements.iter().rev()).find_map(|placement| placement.cell_at(p, data))
    }

    /// Whether a placement writes a solid cell above `p` in its column.
    fn solid_above(&self, [x, y, z]: [i32; 3], data: &super::GroundData) -> bool {
        let top = (self.placements.iter())
            .filter(|placement| placement.covers_column(x, z))
            .map(|placement| placement.origin[1] + 64)
            .max();
        top.is_some_and(|top| {
            (y + 1..=top.min(COLUMN_HEIGHT - 1))
                .any(|wy| self.written([x, wy, z], data).is_some_and(|c| c.is_solid()))
        })
    }
}

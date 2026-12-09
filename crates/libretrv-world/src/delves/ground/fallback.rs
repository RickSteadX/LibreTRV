//! trvd's own rooms (D1a), carved by recipe when the owner's archive is absent
//! (data/delves/fallback_rooms.yaml): one family per class, each meeting the opening contract, with
//! its anchors. A recipe's air is its rooms and openings less its steps and pedestals; around the
//! air a lining of dirt, then shell (dirt within 2 cells of the box's planes: the face plane is dirt
//! to the edge, gap-1-8 §2); path on every solid cell the air stands on; then the anchors it lists
//! and those it draws from the cave by their tags' rules (gap-2-12 §1.2).

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, LazyLock};

use serde::Deserialize;

use super::templates::{Class, EDGE, Face, Grid, RoomSource, Rooms, SPAN, Template};
use super::{Dice, GroundData, hash};

/// data/delves/fallback_rooms.yaml. Its file holds each value's source.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct FallbackData {
    pub src: String,
    pub lining: Lining,
    pub dirt: (u16, u32),
    pub shell: (u16, u32),
    pub path: u16,
    pub path_shades: Vec<(u32, u32)>,
    pub arch: Vec<[i32; 2]>,
    pub up_hole: [i32; 2],
    pub down_hole: [i32; 2],
    pub spacing: i32,
    pub families: Vec<Recipe>,
}

/// fallback_rooms.yaml `lining`: cells of dirt, then of shell, around the air.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Lining {
    pub dirt: u8,
    pub shell: u8,
}

/// One family's recipe.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Recipe {
    pub name: String,
    pub class: Class,
    pub faces: String,
    pub rooms: Vec<Bx>,
    pub openings: Vec<Opening>,
    #[serde(default)]
    pub steps: Vec<Bx>,
    pub anchors: Vec<[i32; 4]>,
    pub picks: BTreeMap<u8, usize>,
}

/// A box of cells, both corners inside.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Bx {
    pub min: [i32; 3],
    pub max: [i32; 3],
}

impl Bx {
    fn cells(self) -> impl Iterator<Item = [i32; 3]> {
        let Bx { min, max } = self;
        (min[1]..=max[1]).flat_map(move |y| {
            (min[2]..=max[2]).flat_map(move |z| (min[0]..=max[0]).map(move |x| [x, y, z]))
        })
    }
}

/// An opening cut from a face `depth` cells in, through the margin: a side face's arch over the
/// path floor, U's and D's hole.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Opening {
    pub face: Face,
    pub depth: i32,
}

/// The fallback rooms of the built-in data, carved once.
///
/// # Panics
///
/// Never: the built-in recipes carve (tested).
#[must_use]
pub fn rooms() -> Arc<Rooms> {
    static ROOMS: LazyLock<Arc<Rooms>> = LazyLock::new(|| {
        let data = super::super::DelveData::builtin();
        Arc::new(carve_all(&data.fallback_rooms, &data.ground).expect("the fallback rooms"))
    });
    Arc::clone(&ROOMS)
}

/// Every family of `data`.
///
/// # Errors
///
/// A recipe that does not carve ([`carve`]), or a set of rooms short of a class.
pub fn carve_all(data: &FallbackData, ground: &GroundData) -> Result<Rooms, String> {
    let templates = data
        .families
        .iter()
        .map(|recipe| carve(data, ground, recipe))
        .collect::<Result<Vec<_>, _>>()?;
    let rooms = Rooms::new(templates, RoomSource::Fallback);
    rooms.check()?;
    Ok(rooms)
}

/// Whether `p` lies within 2 cells of a plane of the box (or in its margin).
fn near_plane(p: [i32; 3]) -> bool {
    p.iter().any(|&v| v <= 1 || v >= EDGE - 2)
}

/// The flat index of `p` in the region, `None` outside −1..=64.
fn at(p: [i32; 3]) -> Option<usize> {
    let inside = |v: i32| (-1..=EDGE).contains(&v);
    p.iter().all(|&v| inside(v)).then(|| {
        let [x, y, z] = p.map(|v| (v + 1) as usize);
        let span = SPAN as usize;
        (y * span + z) * span + x
    })
}

/// The cells of `opening`.
fn opening_cells(data: &FallbackData, floor: i32, opening: Opening) -> Vec<[i32; 3]> {
    let Opening { face, depth } = opening;
    let inward = |near: bool| -> (i32, i32) {
        if near {
            (-1, depth - 1)
        } else {
            (EDGE - depth, EDGE)
        }
    };
    let mut cells = Vec::new();
    match face {
        Face::E | Face::W | Face::S | Face::N => {
            let (from, to) = inward(matches!(face, Face::W | Face::N));
            for (row, &[lo, hi]) in data.arch.iter().enumerate() {
                let y = floor + 1 + row as i32;
                for along in from..=to {
                    for across in lo..=hi {
                        cells.push(match face {
                            Face::E | Face::W => [along, y, across],
                            _ => [across, y, along],
                        });
                    }
                }
            }
        }
        Face::U | Face::D => {
            let [lo, hi] = if face == Face::U {
                data.up_hole
            } else {
                data.down_hole
            };
            let (from, to) = inward(face == Face::D);
            for y in from..=to {
                for z in lo..=hi {
                    for x in lo..=hi {
                        cells.push([x, y, z]);
                    }
                }
            }
        }
    }
    cells
}

/// The family of `recipe`.
///
/// # Errors
///
/// A face letter that does not read, or an anchor tag past a byte.
pub fn carve(
    data: &FallbackData,
    ground: &GroundData,
    recipe: &Recipe,
) -> Result<Template, String> {
    let name = &recipe.name;
    let cells = (SPAN * SPAN * SPAN) as usize;
    let mut air = vec![false; cells];
    let mut kept = vec![false; cells];
    let set = |grid: &mut Vec<bool>, p: [i32; 3], value: bool| {
        if let Some(i) = at(p) {
            grid[i] = value;
        }
    };
    for room in &recipe.rooms {
        room.cells().for_each(|p| set(&mut air, p, true));
    }
    for &opening in &recipe.openings {
        for p in opening_cells(data, ground.contract.floor_y, opening) {
            set(&mut air, p, true);
        }
    }
    for step in &recipe.steps {
        step.cells().for_each(|p| set(&mut air, p, false));
    }
    let explicit = recipe
        .anchors
        .iter()
        .map(|&[tag, x, y, z]| {
            u8::try_from(tag)
                .map(|tag| (tag, [x, y, z]))
                .map_err(|_| format!("{name}: anchor tag {tag}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    // A dirt pedestal under each explicit prop slot and the first game-object slot.
    let first_object = explicit.iter().position(|&(tag, _)| tag == 14);
    for (i, &(tag, [x, y, z])) in explicit.iter().enumerate() {
        if tag == 16 || Some(i) == first_object {
            let mut below = y - 1;
            while at([x, below, z]).is_some_and(|i| air[i]) {
                set(&mut air, [x, below, z], false);
                set(&mut kept, [x, below, z], true);
                below -= 1;
            }
        }
    }
    // Chebyshev distance from the air, up to the lining's depth.
    let reach = i32::from(data.lining.dirt) + i32::from(data.lining.shell);
    let mut distance = vec![i32::MAX; cells];
    let mut queue = VecDeque::new();
    for (i, &is_air) in air.iter().enumerate() {
        if is_air {
            distance[i] = 0;
            queue.push_back(i);
        }
    }
    let span = SPAN as usize;
    let position = |i: usize| {
        let x = i % span;
        let z = i / span % span;
        let y = i / span / span;
        [x, y, z].map(|v| v as i32 - 1)
    };
    while let Some(i) = queue.pop_front() {
        let d = distance[i];
        if d >= reach {
            continue;
        }
        let p = position(i);
        for dy in -1..=1 {
            for dz in -1..=1 {
                for dx in -1..=1 {
                    if let Some(j) = at([p[0] + dx, p[1] + dy, p[2] + dz])
                        && distance[j] > d + 1
                    {
                        distance[j] = d + 1;
                        queue.push_back(j);
                    }
                }
            }
        }
    }
    let shades: Vec<(u32, f64)> = data
        .path_shades
        .iter()
        .map(|&(shade, count)| (shade, f64::from(count)))
        .collect();
    let mut grid = Grid::new();
    for i in 0..cells {
        let p = position(i);
        let d = distance[i];
        let over = at([p[0], p[1] + 1, p[2]]).is_some_and(|j| air[j]);
        let cell = if air[i] {
            Some((0, 0))
        } else if d == i32::MAX || d > reach {
            None
        } else if over && !kept[i] {
            let mut dice = Dice::new(hash(&[hash_name(name), 36, pack(p)]));
            let shade = dice.weighted(&shades).map_or(15, |k| shades[k].0);
            Some((data.path, shade))
        } else if d <= i32::from(data.lining.dirt) || near_plane(p) {
            Some(data.dirt)
        } else {
            Some(data.shell)
        };
        grid.set(p, cell);
    }
    let mut anchors = explicit.clone();
    for (&tag, &count) in &recipe.picks {
        anchors.extend(pick(&grid, name, tag, count, data.spacing, &explicit));
    }
    anchors.sort_unstable();
    let faces = recipe
        .faces
        .chars()
        .map(|letter| Face::of_letter(letter).ok_or_else(|| format!("{name}: face {letter}")))
        .collect::<Result<Vec<_>, _>>()?;
    grid.freeze(name.clone(), recipe.class, faces, 1, anchors)
}

/// A number of `name` for the draws.
fn hash_name(name: &str) -> u64 {
    name.bytes().fold(0xCBF2_9CE4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3)
    })
}

/// `p` as one number for the draws.
fn pack([x, y, z]: [i32; 3]) -> u64 {
    let v = |v: i32| u64::from((v + 1) as u32 & 0xFF);
    v(x) | v(y) << 8 | v(z) << 16
}

/// `count` anchors of `tag` drawn from the cave of `grid` by the tag's rule (gap-2-12 §1.2),
/// `spacing` apart, none on an anchor of `taken`: 9 a ceiling cell (air under a solid), 10 a
/// liquid source (air over path, air above), 11 a tag light (air with air above and below), 16 a
/// prop slot (air over path, outside the marker square of the room point).
fn pick(
    grid: &Grid,
    name: &str,
    tag: u8,
    count: usize,
    spacing: i32,
    taken: &[(u8, [i32; 3])],
) -> Vec<(u8, [i32; 3])> {
    let air = |p: [i32; 3]| grid.get(p).is_some_and(|(kind, _)| kind == 0);
    let solid = |p: [i32; 3]| grid.get(p).is_some_and(|(kind, _)| kind != 0);
    let path = |p: [i32; 3]| grid.get(p).is_some_and(|(kind, _)| kind == 36);
    let point = taken.iter().find(|(t, _)| *t == 15).map(|&(_, p)| p);
    let off_marker = |[x, _, z]: [i32; 3]| {
        point.is_none_or(|[px, _, pz]| (x - px).abs().max((z - pz).abs()) > 2)
    };
    let fits = |p: [i32; 3]| {
        let [x, y, z] = p;
        let (up, down) = ([x, y + 1, z], [x, y - 1, z]);
        air(p)
            && match tag {
                9 => solid(up),
                10 => path(down) && air(up),
                11 => air(up) && air(down),
                16 => path(down) && air(up) && off_marker(p),
                _ => false,
            }
    };
    let seed = hash(&[hash_name(name), u64::from(tag)]);
    let mut candidates: Vec<(u64, [i32; 3])> = (2..EDGE - 2)
        .flat_map(|y| (2..EDGE - 2).flat_map(move |z| (2..EDGE - 2).map(move |x| [x, y, z])))
        .filter(|&p| fits(p))
        .map(|p| (hash(&[seed, pack(p)]), p))
        .collect();
    candidates.sort_unstable();
    let mut picked: Vec<(u8, [i32; 3])> = Vec::new();
    for (_, p) in candidates {
        if picked.len() >= count {
            break;
        }
        let apart =
            |q: &[i32; 3]| (0..3).map(|i| (p[i] - q[i]).abs()).max().unwrap_or(0) >= spacing;
        let clear = picked.iter().all(|(_, q)| apart(q)) && taken.iter().all(|(_, q)| *q != p);
        if clear {
            picked.push((tag, p));
        }
    }
    picked
}

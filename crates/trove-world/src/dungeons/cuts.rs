//! Captured lairs and the kits they were cut from (docs/worldgen.md section 9; OBSERVED to link
//! each of the owner's cut lairs to its kit). A lair of `world.lairs` holds pieces of its kit,
//! each turned a quarter turn and moved, among the ground cut with it. A cell's key is its kind's
//! class (data/kits.yaml `cut_lairs.same`) and its colour; a piece's plugs, sockets, tags and
//! carves are none of its cells. A piece of `piece_cells` cells whose keys the lair could hold at
//! `share` is looked for: up to `samples` of its cells, those of the keys the lair holds fewest of
//! first while their votes stay within `votes`, vote, for each quarter turn, for the offsets that
//! lay them on a lair cell of their key; at the offset most voted for, its share is that of its
//! cells the lair holds there with their keys, and 0 where no cell may vote. A kit's share is its
//! best piece's.

use std::collections::HashMap;
use std::path::PathBuf;

use trove_content::dungeon::{Kit, PieceCell};

use super::{KitClass, KitDraw, Kits, OutOfDraw, PieceSource, turn};
use crate::data::CutLairs;
use crate::worlds::Biome;

/// A cell's key: its kind's class and its colour.
type Key = (u16, u32);

/// The most cells a side a lair's or piece's cells are taken over, from their lowest corner (ours,
/// far past the 256 a read allows, so that no offset overflows).
const SIDE: i32 = 1 << 16;

/// `cell`'s key: its kind as the first of the `same` list that holds it.
fn key(cell: &PieceCell, same: &[Vec<u16>]) -> Key {
    let class = same.iter().find(|kinds| kinds.contains(&cell.kind));
    let kind = class.and_then(|kinds| kinds.first()).copied();
    (kind.unwrap_or(cell.kind), cell.data & 0xFF_FFFF)
}

/// `pos` from `low`, if it lies within [`SIDE`] cells of it on each axis.
fn from_low(pos: [i32; 3], low: [i32; 3]) -> Option<[i32; 3]> {
    let mut out = [0; 3];
    for axis in 0..3 {
        let d = pos[axis].checked_sub(low[axis])?;
        out[axis] = Some(d).filter(|d| (0..SIDE).contains(d))?;
    }
    Some(out)
}

/// `cells` from their lowest corner, with their keys.
fn keyed(cells: &[PieceCell], same: &[Vec<u16>]) -> Vec<([i32; 3], Key)> {
    let low = std::array::from_fn(|a| cells.iter().map(|c| c.pos[a]).min().unwrap_or(0));
    let at = |cell: &PieceCell| Some((from_low(cell.pos, low)?, key(cell, same)));
    cells.iter().filter_map(at).collect()
}

/// What a captured lair's match found ([`links`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Found {
    /// The kit of `kits` it was cut from, by index, and the share of that kit's piece it holds.
    Kit(usize, f64),
    /// No kit's piece at `share`.
    Nothing,
    /// It gave up: a piece of the lair did not read, its box holds more than `box_cells` cells,
    /// or its votes passed `work`.
    GaveUp,
}

/// Each of `lairs` that has a biome, by index, with what its match found among `kits`: the best
/// lair, recipe lair or crowd lair of its biome at `rules.share` or more, else the best of no
/// biome.
pub(super) fn links(lairs: &Kits, kits: &Kits, rules: &CutLairs) -> Vec<(usize, Found)> {
    let mut palettes = HashMap::new();
    let mut found = Vec::new();
    for (index, (lair, draw)) in lairs.draws().enumerate() {
        let Some(&biome) = draw.biomes.first() else {
            continue;
        };
        let lair = Lair::of(lair, lairs.source().as_ref(), rules);
        let cut = lair.map_or(Found::GaveUp, |lair| {
            lair.cut_from(kits, biome, rules, &mut palettes)
        });
        found.push((index, cut));
    }
    found
}

/// A piece's keys, each with how many of its cells hold it; `None` for a piece that does not read.
type Palettes = HashMap<PathBuf, Option<Vec<(Key, usize)>>>;

/// A captured lair's cells, from their lowest corner, by place and by key.
struct Lair {
    size: [usize; 3],
    /// Per cell of its box, x first, its key's number and 1, or 0 for none.
    grid: Vec<u32>,
    numbers: HashMap<Key, u32>,
    /// By key number, where its cells lie.
    places: Vec<Vec<[i32; 3]>>,
}

impl Lair {
    /// The cells of `kit`'s pieces, each at its own place; `None` where one does not read or its
    /// box holds more than `rules.box_cells` cells.
    fn of(kit: &Kit, source: &dyn PieceSource, rules: &CutLairs) -> Option<Self> {
        let mut cells = Vec::new();
        for piece in &kit.pieces {
            cells.extend(source.cells(&piece.shape).ok()?.cells.iter().copied());
        }
        let cells = keyed(&cells, &rules.same);
        // From their lowest corner, each axis within SIDE: the conversions are exact.
        let size: [usize; 3] = std::array::from_fn(|a| {
            cells
                .iter()
                .map(|(p, _)| p[a] as usize + 1)
                .max()
                .unwrap_or(0)
        });
        let volume = size.iter().try_fold(1usize, |v, &side| v.checked_mul(side));
        let mut grid = vec![0; volume.filter(|&v| v <= rules.box_cells)?];
        let (mut numbers, mut places) = (HashMap::new(), Vec::<Vec<[i32; 3]>>::new());
        for (pos, key) in cells {
            let number = *numbers.entry(key).or_insert_with(|| {
                places.push(Vec::new());
                (places.len() - 1) as u32
            });
            places[number as usize].push(pos);
            let [x, y, z] = pos.map(|v| v as usize);
            grid[(x * size[1] + y) * size[2] + z] = number + 1;
        }
        Some(Self {
            size,
            grid,
            numbers,
            places,
        })
    }

    /// The number of the key of the cell at `pos`, if the lair holds one there.
    fn number_at(&self, pos: [i32; 3]) -> Option<u32> {
        let mut index = 0;
        for (&v, &side) in pos.iter().zip(&self.size) {
            let v = usize::try_from(v).ok().filter(|&v| v < side)?;
            index = index * side + v;
        }
        self.grid[index].checked_sub(1)
    }

    /// The kit of `kits` this lair of `biome` was cut from (module docs, [`links`]).
    fn cut_from(
        &self,
        kits: &Kits,
        biome: Biome,
        rules: &CutLairs,
        palettes: &mut Palettes,
    ) -> Found {
        let mut work = rules.work;
        // A copy marked as one gives way to the kit it copies; any other has that kit's design
        // (`Kits::join`).
        let candidate = |draw: &KitDraw| {
            matches!(
                draw.class,
                KitClass::Lair | KitClass::Recipe | KitClass::Crowd
            ) && draw.out != Some(OutOfDraw::Copy)
        };
        for no_biome in [false, true] {
            let mut best: Option<(usize, f64)> = None;
            for (index, (kit, draw)) in kits.draws().enumerate() {
                let here = if no_biome {
                    draw.biomes.is_empty()
                } else {
                    draw.biomes.contains(&biome)
                };
                if !here || !candidate(draw) {
                    continue;
                }
                let source = kits.source().as_ref();
                let Some(share) = self.share_of(kit, source, rules, palettes, &mut work) else {
                    return Found::GaveUp;
                };
                if share >= rules.share && best.is_none_or(|(_, best)| share > best) {
                    best = Some((index, share));
                }
            }
            if let Some((index, share)) = best {
                return Found::Kit(index, share);
            }
        }
        Found::Nothing
    }

    /// The share of `kit`'s best piece this lair holds; `None` once `work` is spent.
    fn share_of(
        &self,
        kit: &Kit,
        source: &dyn PieceSource,
        rules: &CutLairs,
        palettes: &mut Palettes,
        work: &mut usize,
    ) -> Option<f64> {
        let [fewest, most] = rules.piece_cells;
        let mut best = 0.0_f64;
        for piece in &kit.pieces {
            let shape = &piece.shape;
            if best >= 1.0 || !(fewest..=most).contains(&shape.cells) {
                continue;
            }
            let palette = palettes.entry(shape.path.clone()).or_insert_with(|| {
                let cells = source.cells(shape).ok()?;
                let mut counts = HashMap::new();
                for (_, key) in keyed(&cells.cells, &rules.same) {
                    *counts.entry(key).or_insert(0) += 1;
                }
                Some(counts.into_iter().collect())
            });
            let Some(palette) = palette else {
                continue;
            };
            // The most of its cells the lair could hold, key by key.
            let held = |&(key, count): &(Key, usize)| {
                let number = self.numbers.get(&key);
                number.map_or(0, |&n| count.min(self.places[n as usize].len()))
            };
            let cells: usize = palette.iter().map(|(_, count)| count).sum();
            let could = palette.iter().map(held).sum::<usize>();
            // At most a piece's 16 M cells: the conversions are exact.
            if (could as f64) < rules.share * cells as f64 {
                continue;
            }
            let Ok(read) = source.cells(shape) else {
                continue;
            };
            best = best.max(self.share(&keyed(&read.cells, &rules.same), rules, work)?);
        }
        Some(best)
    }

    /// The share of a piece's `cells` this lair holds at the place its samples vote for; `None`
    /// once `work` is spent.
    fn share(&self, cells: &[([i32; 3], Key)], rules: &CutLairs, work: &mut usize) -> Option<f64> {
        let numbered: Vec<([i32; 3], Option<u32>)> = cells
            .iter()
            .map(|(pos, key)| (*pos, self.numbers.get(key).copied()))
            .collect();
        let mut samples: Vec<(usize, [i32; 3], u32)> = numbered
            .iter()
            .filter_map(|&(pos, n)| n.map(|n| (self.places[n as usize].len(), pos, n)))
            .collect();
        samples.sort_unstable();
        // The rarest first, while their votes stay within `rules.votes` a turn. Where the rarest
        // alone would cast more, none votes: one cell's votes single out no place.
        let (mut kept, mut cast) = (0, 0);
        for &(count, ..) in samples.iter().take(rules.samples) {
            if cast + count > rules.votes {
                break;
            }
            (kept, cast) = (kept + 1, cast + count);
        }
        samples.truncate(kept);
        let (mut best, mut votes) = (0, HashMap::new());
        for turns in 0..4 {
            votes.clear();
            for &(count, pos, n) in &samples {
                *work = work.checked_sub(count)?;
                let [x, y, z] = turn(pos, turns);
                for &[a, b, c] in &self.places[n as usize] {
                    *votes.entry([a - x, b - y, c - z]).or_insert(0_u32) += 1;
                }
            }
            // The offset most voted for, the least of those tied.
            let most = votes.iter().max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)));
            let Some((&[dx, dy, dz], _)) = most else {
                continue;
            };
            let hit = |&(pos, n): &([i32; 3], Option<u32>)| {
                let [x, y, z] = turn(pos, turns);
                n.is_some() && self.number_at([x + dx, y + dy, z + dz]) == n
            };
            best = best.max(numbered.iter().filter(|cell| hit(cell)).count());
        }
        // At most a piece's 16 M cells: the conversions are exact.
        Some(best as f64 / cells.len().max(1) as f64)
    }
}

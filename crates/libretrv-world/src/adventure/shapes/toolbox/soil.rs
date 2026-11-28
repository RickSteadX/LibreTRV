//! The soil tree (design wg2 2.1): a column's grass plus dirt (snow plus permafrost in the tundra,
//! sand plus dirt in the isles) is `floor(sampler(simplex, scale 100, out 4..12))` at its absolute
//! block `(x, z)`, no seed: exact on 95.5 to 100 % of the official columns of 20 of the 25 paths
//! (OBSERVED, the surveys and their review). The spires take an offset variant: the same value
//! moved before the floor (`floor(v + 0.77)`, exact or one deeper on 99.8 %).

use std::sync::LazyLock;

use super::noise::{Sampler, simplex_sampler};
use crate::adventure::shapes::data::Soil;

/// The tree: the exe's default `sampler` of a default `simplex`, out 4 to 12 (FACT, the node
/// defaults; OBSERVED, its fit).
static TREE: LazyLock<Sampler> = LazyLock::new(|| simplex_sampler(1, 100.0, 4.0, 12.0));

/// The tree's value at the block column `(x, z)`, before the floor: 4 to 12.
pub(crate) fn tree(x: i32, z: i32) -> f32 {
    // Block coordinates of a world are well within an f32's whole numbers.
    TREE.eval2(x as f32, z as f32)
}

/// The depth of the first stone under the top of the block column `(x, z)` by `soil`: the
/// surface and the soil under it together (`Layers::soil_depth`); `None` for the legacy soil,
/// which the legacy shape works out itself.
pub(crate) fn depth(soil: Soil, x: i32, z: i32) -> Option<i32> {
    let v = match soil {
        Soil::Tree => tree(x, z),
        Soil::TreeOffset(offset) => tree(x, z) + offset as f32,
        Soil::Legacy => return None,
    };
    // 4 to 13: the conversion is exact.
    Some(v.floor() as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The probe port's `Sampler::new(Simplex::default()).out(4, 12).eval2(x, z)`, the reference
    /// the surveys fitted (bits printed by a scratch program over it, outside the repository).
    const TREE_BITS: [(i32, i32, u32); 8] = [
        (0, 0, 0x4100_0000),
        (1, 0, 0x40FA_678C),
        (-37, 512, 0x40CE_155C),
        (1000, -1000, 0x4100_0000),
        (-4321, -87, 0x40B9_E192),
        (250, 250, 0x40CC_AED8),
        (12345, 678, 0x411F_CA43),
        (-1, -1, 0x4102_CBA8),
    ];

    #[test]
    fn the_tree_gives_the_exe_ports_values_and_the_offset_deepens_it() {
        for (x, z, bits) in TREE_BITS {
            let v = tree(x, z);
            assert_eq!(v.to_bits(), bits, "{x} {z}");
            assert_eq!(depth(Soil::Tree, x, z), Some(v.floor() as i32));
        }
        // floor(7.83 + 0.77) = 8 against 7; floor(8.0 + 0.77) = 8 as before.
        assert_eq!(depth(Soil::Tree, 1, 0), Some(7));
        assert_eq!(depth(Soil::TreeOffset(0.77), 1, 0), Some(8));
        assert_eq!(depth(Soil::TreeOffset(0.77), 0, 0), Some(8));
        assert_eq!(depth(Soil::Legacy, 0, 0), None);
        let range = (-300..300).flat_map(|x| (-300..300).map(move |z| (7 * x, 5 * z)));
        assert!(
            range
                .map(|(x, z)| depth(Soil::Tree, x, z).unwrap())
                .all(|d| (4..=12).contains(&d))
        );
    }
}

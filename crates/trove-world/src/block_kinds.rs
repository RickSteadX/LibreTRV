//! What the client's block types say about a map cell's kind: how hard a block of that kind is and
//! how much damage it takes before it breaks.
//!
//! FACT, docs/research/protocol-map/mining.md section 2.1: the client builds every block type in
//! code (`FUN_14056eca0`) and registers each by kind (`FUN_1405586b0`, table `0x1413CFF30`); the
//! values are in no install file. A type's hardness is slot +0xC0 and its maximum health slot
//! +0xC8; the base constructor (`FUN_140557ff0`) sets 200 and 10. The client damages a block only
//! when its hardness is at most the attack's power (300 for the block tool) and breaks it once its
//! damage reaches the maximum (mining.md sections 1.3 and 2.2), so a server that wears blocks down
//! must tally against the same maxima.
//!
//! The terrain types index a table per variant with the cell's material value (wire data bits 0 to
//! 23), clamped to its last entry; of the kinds below only stone and hard stone change with the
//! variant. A world tier from a world service scales the terrain types' health (`FUN_140925a30`);
//! troved's hub sends no such service, so its tier is 0 and nothing scales (INFERRED, mining.md
//! section 2.1).
//!
//! UNKNOWN: some 30 more types (path, desert rock, snow, ice, glass, gold and others) register
//! through helpers whose kind numbers the pass did not resolve. They, and every kind the table
//! does not name, take stone's values here, as the client gives a kind it does not register
//! (FACT for those; a guess for the unresolved ones, on the side that lets the client, not the
//! server, decide when such a block breaks).
//!
//! Which kinds stop a player is FACT for all of them ([`collides`]): the registering function sets
//! every type's flags, and the client's collision reads only those.

/// One row of the table: the kinds, their hardness, their maximum health.
type Row = (&'static [u16], u32, u32);

/// The client's block types by kind (FACT, mining.md section 2.1).
const KINDS: [Row; 22] = [
    // Dirt, every variant.
    (&[1], 200, 150),
    // Grass.
    (&[2], 200, 50),
    // Stone; variants 11 to 14 take [`STONE_HARD_VARIANTS`].
    (&[3], 200, 600),
    // Prefab.
    (&[4], 200, 50),
    // Sign.
    (&[7], 200, 175),
    // Grass tufts, bushes, flowers, reeds.
    (&[8, 9, 34, 106], 100, 1),
    // Bedrock: the base constructor's maximum.
    (&[15], 900, 10),
    // Whitebox: the base constructor's maximum.
    (&[17], 1_000, 10),
    // Sand.
    (&[20], 200, 40),
    // Unnamed in the exe: the hub's plaza.
    (&[23], 500, 110),
    // Textured, player colour, glowing; and unnamed ones.
    (&[10, 24, 55, 21, 25, 26, 52], 200, 50),
    // Canopy.
    (&[30], 200, 50),
    // Hard dirt.
    (&[50], 500, 350),
    // Hard stone; variants 11 to 14 as stone's.
    (&[51], 500, 600),
    // Prefab decoration.
    (&[59], 200, 50),
    // Prefab indestructible.
    (&[60], 900, 175),
    // Chest.
    (&[61], 200, 175),
    // Liquids: water, lava, plasma, chocolate, acid, milk, balefire.
    (
        &[19, 65, 68, 69, 70, 71, 73, 80, 81, 83, 84, 86, 87, 95, 96],
        900,
        100,
    ),
    // Glowing grass.
    (&[104], 200, 50),
    // Prefab no collision, prefab intangible.
    (&[105, 107], 900, 75),
    // Dungeon turrets and traps.
    (&[152, 153, 155], 500, 150),
    // Interactive dungeon gate.
    (&[157], 900, 200),
];

/// Stone, the kind the client takes for one it does not register (FACT: `FUN_1405586b0` falls
/// back to kind 3 for an unknown kind and for one of 256 and above).
pub const FALLBACK_KIND: u16 = 3;

/// The maximum health of stone and hard stone from variant 11 on: variants 11 to 14 hold 1,200
/// (FACT), and a higher variant is clamped to the table's last entry (FACT), which holds 1,200 if
/// the table ends at 14 as the note reads (INFERRED).
pub const STONE_HARD_VARIANTS: u32 = 1_200;

/// The first variant of stone and hard stone with [`STONE_HARD_VARIANTS`].
const FIRST_HARD_VARIANT: u32 = 11;

/// The row of `kind`, or of [`FALLBACK_KIND`] when the table has none.
fn row(kind: u16) -> &'static Row {
    let find = |kind: u16| KINDS.iter().find(|(kinds, _, _)| kinds.contains(&kind));
    find(kind)
        .or_else(|| find(FALLBACK_KIND))
        .unwrap_or(&KINDS[2])
}

/// The hardness of a block of `kind`: an attack whose power is below it does not damage the
/// block (FACT, module docs).
#[must_use]
pub fn hardness(kind: u16) -> u32 {
    row(kind).1
}

/// The maximum health of a block of `kind` whose material value (a cell's wire data bits 0 to 23)
/// is `variant`: the damage at which the client breaks it (FACT, module docs). Only stone (3) and
/// hard stone (51) depend on the variant.
#[must_use]
pub fn max_health(kind: u16, variant: u32) -> u32 {
    let (kinds, _, max) = row(kind);
    let stony = kinds.contains(&3) || kinds.contains(&51);
    if stony && variant >= FIRST_HARD_VARIANT {
        STONE_HARD_VARIANTS
    } else {
        *max
    }
}

/// The kinds whose blocks stop a moving player: the client's collision sweep takes a cell only when
/// its type's flags (type slot +0x20) hold one of the bits 0x40E (FACT, `FUN_1408b9c60`). Every
/// type registers in `FUN_14056eca0` (through `FUN_1405586b0`, its only caller), with the base
/// flags 0xE7F (`FUN_140557ff0`, 0xC7F for the prefab types, `FUN_140586780`) unless it sets its
/// own: none for air and the intangible prefab (107), and flags without those bits for the liquids,
/// the plants (8, 9, 34, 106), the prefab decoration (59), the prefab without collision (105) and
/// kinds 5, 39, 62, 63, 64, 74, 150, 160, 162, 171, 173, 174, 180 and 181. A kind the client does
/// not register has no flags and stops nothing. Read on 2026-10-23 from the 119 registrations
/// (docs/research/s10-remote-player-motion.md section 4).
const COLLIDING: [u16; 80] = [
    1, 2, 3, 4, 6, 7, 10, 11, 12, 15, 16, 17, 18, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 35,
    36, 37, 38, 50, 51, 52, 53, 54, 55, 56, 57, 58, 60, 61, 66, 72, 75, 76, 77, 78, 79, 82, 85, 89,
    90, 91, 92, 93, 94, 97, 100, 101, 102, 103, 104, 108, 109, 120, 121, 122, 151, 152, 153, 154,
    155, 156, 157, 158, 159, 161, 172, 175, 176, 177, 178,
];

/// Whether a block of `kind` stops a player moving into its cell, as the client's collision
/// decides (the kinds whose flags it takes, module docs): terrain, the plaza, prefab blocks and the
/// like do; air, liquids, plants and decorations do not.
#[must_use]
pub fn collides(kind: u16) -> bool {
    COLLIDING.binary_search(&kind).is_ok()
}

/// The variant of a cell's data word: its material value, wire data bits 0 to 23 (FACT,
/// docs/research/protocol-map/world.md section 2.1).
#[must_use]
pub fn variant(data: u32) -> u32 {
    data & 0x00FF_FFFF
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terrain_and_prefab_blocks_stop_a_player_and_liquids_plants_and_air_do_not() {
        assert!(COLLIDING.windows(2).all(|pair| pair[0] < pair[1]));
        // Dirt, grass, stone, the plaza, colour blocks, prefab blocks, bedrock, chests.
        for kind in [1, 2, 3, 23, 24, 4, 60, 15, 61] {
            assert!(collides(kind), "{kind}");
        }
        // Air, water and lava, grass tufts and flowers, the prefab decoration, the prefabs without
        // collision and intangible, and a kind the client does not register.
        for kind in [0, 19, 65, 8, 9, 34, 106, 59, 105, 107, 162, 200] {
            assert!(!collides(kind), "{kind}");
        }
    }

    #[test]
    fn block_health_follows_the_kind_table() {
        // mining.md section 2.1, row by row.
        assert_eq!(
            (hardness(1), max_health(1, 0), max_health(1, 13)),
            (200, 150, 150)
        );
        assert_eq!((hardness(2), max_health(2, 1)), (200, 50));
        assert_eq!(
            (hardness(3), max_health(3, 0), max_health(3, 10)),
            (200, 600, 600)
        );
        for variant in [11, 12, 14] {
            assert_eq!(max_health(3, variant), 1_200, "stone variant {variant}");
            assert_eq!(
                max_health(51, variant),
                1_200,
                "hard stone variant {variant}"
            );
        }
        assert_eq!(max_health(3, 0x01_0203), 1_200, "clamped to the last entry");
        assert_eq!((hardness(51), max_health(51, 2)), (500, 600));
        assert_eq!((hardness(4), max_health(4, 0)), (200, 50));
        assert_eq!((hardness(7), max_health(7, 0)), (200, 175));
        for kind in [8, 9, 34, 106] {
            assert_eq!(
                (hardness(kind), max_health(kind, 0)),
                (100, 1),
                "kind {kind}"
            );
        }
        assert_eq!((hardness(15), max_health(15, 0)), (900, 10));
        assert_eq!((hardness(17), max_health(17, 0)), (1_000, 10));
        assert_eq!((hardness(20), max_health(20, 0)), (200, 40));
        assert_eq!((hardness(23), max_health(23, 0x12_3456)), (500, 110));
        for kind in [10, 24, 55, 21, 25, 26, 52, 30, 59, 104] {
            assert_eq!(
                (hardness(kind), max_health(kind, 0x80_8080)),
                (200, 50),
                "kind {kind}"
            );
        }
        assert_eq!((hardness(50), max_health(50, 0)), (500, 350));
        assert_eq!((hardness(60), max_health(60, 0)), (900, 175));
        assert_eq!((hardness(61), max_health(61, 0)), (200, 175));
        for kind in [19, 65, 68, 69, 70, 71, 73, 80, 81, 83, 84, 86, 87, 95, 96] {
            assert_eq!(
                (hardness(kind), max_health(kind, 0)),
                (900, 100),
                "kind {kind}"
            );
        }
        assert_eq!((hardness(105), max_health(107, 0)), (900, 75));
        for kind in [152, 153, 155] {
            assert_eq!(
                (hardness(kind), max_health(kind, 0)),
                (500, 150),
                "kind {kind}"
            );
        }
        assert_eq!((hardness(157), max_health(157, 0)), (900, 200));
        // A kind the table does not name is stone, variants included.
        for kind in [0, 5, 18, 999, u16::MAX] {
            assert_eq!(
                (hardness(kind), max_health(kind, 0), max_health(kind, 12)),
                (200, 600, 1_200),
                "kind {kind}"
            );
        }
        // Every kind is in one row only.
        let mut seen = std::collections::HashSet::new();
        for (kinds, _, _) in KINDS {
            for kind in kinds {
                assert!(seen.insert(*kind), "kind {kind} twice");
            }
        }
        assert_eq!(variant(0x6012_3456), 0x12_3456);
    }
}

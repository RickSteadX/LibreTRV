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
//! The resource block, kind 27 (the ores, [`RESOURCE_KIND`]), has slots of its own that read the
//! cell's value, its ore model: [`resource_hardness`] and [`resource_max_health`] (FACT, read on
//! 2026-10-27 from its type's vtable `0x1410ED600`, built by `FUN_140569070`; docs/research/
//! protocol-map/mining.md section 2.1).
//!
//! Every one of the 119 registrations is in the table (FACT, read on 2026-10-27: the kind each
//! passes, the stores into +0x2C and +0x24 after it, and the types whose vtable overrides the two
//! slots). A kind the client does not register takes stone's values, as the client gives it
//! (FACT). Two types read a table by value that the client builds at run time (176, 178; UNKNOWN
//! values): troved takes their fallbacks. The colour types add 50 hardness a level of a value
//! from the world (`FUN_140557c30`), and scale their health in a world of type 17 (`FUN_140557ce0`);
//! neither applies in troved's worlds.
//!
//! Which kinds stop a player is FACT for all of them ([`collides`]): the registering function sets
//! every type's flags, and the client's collision reads only those.

/// One row of the table: the kinds, their hardness, their maximum health.
type Row = (&'static [u16], u32, u32);

/// The client's block types by kind (FACT, mining.md section 2.1; every one of the 119
/// registrations of `FUN_14056eca0` read on 2026-10-27, with the type names the exe gives).
const KINDS: [Row; 44] = [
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
    // Grass tufts, bushes, flowers, reeds; sprouts and plants (62, 63); the boat booster (173).
    (&[8, 9, 34, 106, 62, 63, 173], 100, 1),
    // Bedrock, the spawner (75) and the air current (159): the base constructor's maximum.
    (&[15, 75, 159], 900, 10),
    // Whitebox: the base constructor's maximum.
    (&[17], 1_000, 10),
    // Sand.
    (&[20], 200, 40),
    // Unnamed in the exe: the hub's plaza.
    (&[23], 500, 110),
    // Textured, player colour, glowing and the other colour types (`$Block_Color_name`,
    // `FUN_140557bf0`); the music note and instrument (90, 91), the LED (94), the particles (93,
    // 89), the collision target (160), the transmute types (161, 162) and the mimic (172).
    (
        &[
            10, 24, 55, 21, 25, 26, 52, 28, 11, 12, 90, 91, 94, 93, 89, 160, 161, 162, 172,
        ],
        200,
        50,
    ),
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
    // Chest; the game-object block (5), the sky projector (180), the jukebox (181), the
    // matchmaker (177), the switchable portal (77) and the unnamed 29, 76, 78 and 175.
    (&[61, 5, 180, 181, 177, 77, 29, 76, 78, 175], 200, 175),
    // Liquids: water, lava, plasma, chocolate, acid, milk, balefire; and 67, 171 and 179.
    (
        &[
            19, 65, 67, 68, 69, 70, 71, 73, 80, 81, 83, 84, 86, 87, 95, 96, 171, 179,
        ],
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
    // The cornerstone base.
    (&[6], 200, 60),
    // Path (`FUN_14056e4a0`).
    (&[36], 500, 330),
    // Desert rock.
    (&[22], 200, 200),
    // Snow, deep snow.
    (&[100, 101], 200, 50),
    // Ice.
    (&[102], 200, 100),
    // Ice floor.
    (&[103], 200, 150),
    // Gold; the colour rock (53); glass (18).
    (&[79, 108, 53, 18], 200, 60),
    // Fake air, glowing glass, stained glass.
    (&[39, 56, 54], 200, 30),
    // The cave floors (35, the undead's 16): stone's values.
    (&[35, 16], 200, 600),
    // Unnamed (`FUN_14057c4c0`) and unnamed (38, `FUN_140585900`'s class).
    (&[37, 38], 200, 1),
    // Unnamed, `FUN_140585730`'s class (66, 72, 74, 82, 85, 97); unnamed (158); the particles' 92.
    (&[66, 72, 74, 82, 85, 97, 158, 92], 200, 100),
    // The anti-gravity block, the plug and the socket, the railroad track of kind 120: the base
    // constructor's maximum.
    (&[174, 57, 58, 120], 200, 10),
    // The power block.
    (&[109], 200, 115),
    // Unnamed (154).
    (&[154], 200, 200),
    // Spikes (their hardness by the cell's data, [`hardness`]).
    (&[150], 200, 150),
    // The falling block.
    (&[156], 500, 100),
    // The monorail track.
    (&[121], 200, 40),
    // The railroad track of kind 122.
    (&[122], 900, 80),
    // The plant of kind 64 (its maximum 1 in one case of its data, `FUN_14055b790`; 175 otherwise).
    (&[64], 200, 175),
    // Kind 151 (its maximum by its value, [`max_health`]).
    (&[151], 200, 100),
    // The spawn-on-destroy block (176): a table by value the client loads (`FUN_14056b910`,
    // UNKNOWN values); a value it lacks takes 200 for both.
    (&[176], 200, 200),
    // Kind 178: a table by value (`FUN_140567610`, UNKNOWN values); a value it lacks takes 900 and
    // 100.
    (&[178], 900, 100),
];

/// Stone, the kind the client takes for one it does not register (FACT: `FUN_1405586b0` falls
/// back to kind 3 for an unknown kind and for one of 256 and above).
pub const FALLBACK_KIND: u16 = 3;

/// The plants' hardness: grass tufts, bushes, flowers and reeds (kinds 8, 9, 34 and 106), the
/// blocks the client's targeting prefers and the only ones a basic attack of power 100 breaks
/// (FACT, module docs; docs/research/protocol-map/mining.md section 2.1). The boat booster (173)
/// shares it and is no plant ([`PLANTS`]).
pub const PLANT_HARDNESS: u32 = 100;

/// The kinds that are plants: grass tufts, bushes, flowers and reeds (8, 9, 34, 106), sprouts and
/// plants (62, 63), the client's soft types by their names (FACT, module docs). The boat booster
/// (173) is as soft but no plant, and the plant of kind 64 is harder; a mount tramples these
/// alone (`crate::attack::is_plant`; which kinds a mount tramples is the server's, since the
/// client sends nothing of it: ours, from the capture's trampled kinds 8 and 34, OBSERVED).
pub const PLANTS: [u16; 6] = [8, 9, 34, 62, 63, 106];

/// The maximum health of stone and hard stone from variant 11 on: variants 11 to 14 hold 1,200
/// (FACT), and a higher variant is clamped to the table's last entry (FACT), which holds 1,200 if
/// the table ends at 14 as the note reads (INFERRED).
pub const STONE_HARD_VARIANTS: u32 = 1_200;

/// The first variant of stone and hard stone with [`STONE_HARD_VARIANTS`].
const FIRST_HARD_VARIANT: u32 = 11;

/// The resource block's kind: the ores (FACT, `$Block_Resource_name`, registered with kind 27
/// in `FUN_14056eca0`).
pub const RESOURCE_KIND: u16 = 27;

/// The hardness of a resource block of value (ore model) `value`: 250, 300 and 400 in turn for
/// the values 11 to 25, 400 for 28, and the type's 200 for every other value (FACT, slot +0xC0
/// `FUN_1405690a0`, its jump table at `0x140569108`). So the block tool (power 300) mines every
/// ore below value 11, which are all an adventure world holds, and an attack of power 200 (most
/// projectiles, the knight's smash) does too; a basic attack of power 100 does not.
#[must_use]
pub fn resource_hardness(value: u32) -> u32 {
    match value {
        11..=25 => [250, 300, 400][(value - 11) as usize % 3],
        28 => 400,
        _ => 200,
    }
}

/// The maximum health of a resource block of value (ore model) `value` (FACT, slot +0xC8
/// `FUN_140569120`, its jump table at `0x1405691F4`; 100 beyond value 33). A world tier would
/// scale it as the terrain's (`FUN_140925a30`); troved's worlds send no tier service, as the
/// official adventure entry holds none, so nothing scales (module docs).
#[must_use]
pub fn resource_max_health(value: u32) -> u32 {
    const BY_VALUE: [u32; 34] = [
        35, 80, 100, 130, 150, 180, 130, 150, 130, 50, 130, 30, 60, 90, 30, 60, 90, 30, 60, 90, 30,
        60, 90, 45, 90, 135, 50, 100, 90, 50, 90, 50, 80, 100,
    ];
    BY_VALUE.get(value as usize).copied().unwrap_or(100)
}

/// The row of `kind`, or of [`FALLBACK_KIND`] when the table has none.
fn row(kind: u16) -> &'static Row {
    let find = |kind: u16| KINDS.iter().find(|(kinds, _, _)| kinds.contains(&kind));
    find(kind)
        .or_else(|| find(FALLBACK_KIND))
        .unwrap_or(&KINDS[2])
}

/// The hardness of a block of `kind` whose material value (a cell's wire data bits 0 to 23) is
/// `variant`: an attack whose power is below it does not damage the block (FACT, module docs).
/// Only the resource block's depends on the value.
#[must_use]
pub fn hardness(kind: u16, variant: u32) -> u32 {
    match kind {
        RESOURCE_KIND => resource_hardness(variant),
        // The spikes are 500 hard when bit 11 of the stored data word is set, wire data bit 3
        // (FACT, `FUN_14056c5c0`; world.md section 2.1 for the bit order).
        SPIKES_KIND if variant & 0x8 != 0 => 500,
        _ => row(kind).1,
    }
}

/// The spikes' kind (`$Block_Spikes_name`).
const SPIKES_KIND: u16 = 150;

/// Kind 151, whose maximum health its value decides (`FUN_140556740`).
const KIND_151: u16 = 151;

/// The maximum health of a block of `kind` whose material value (a cell's wire data bits 0 to 23)
/// is `variant`: the damage at which the client breaks it (FACT, module docs). Only stone (3),
/// hard stone (51) and the resource block (27) depend on the variant.
#[must_use]
pub fn max_health(kind: u16, variant: u32) -> u32 {
    if kind == RESOURCE_KIND {
        return resource_max_health(variant);
    }
    // FACT, `FUN_140556740`: values 2 and 3 take 200, every other value 100.
    if kind == KIND_151 {
        return if (2..=3).contains(&variant) { 200 } else { 100 };
    }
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

/// The kinds that stop a player and not a bullet: their type flags 0x837 lack the bullets' bit 6
/// (INFERRED, [`stops_bullets`]).
const PLAYERS_ONLY: [u16; 4] = [109, 120, 121, 122];

/// The kinds that stop a bullet and not a player: their type flags 0x851 or 0x871 hold bit 6 and
/// none of the players' 0x40E (INFERRED, as [`PLAYERS_ONLY`]).
const BULLETS_ONLY: [u16; 10] = [8, 9, 34, 59, 62, 63, 64, 106, 162, 171];

/// Whether a block of `kind` stops a player's bullet: a projectile meets a cell whose type flags
/// hold its 0xAE f10, 0x40 for every class bullet (FACT `FUN_140900800`, `FUN_1408bd140`), where
/// a player's collision takes 0x40E ([`collides`]). Which kind each flag store of
/// `FUN_14056eca0` belongs to is INFERRED (the pairing gives [`collides`]'s list back but for
/// kind 12): the colliding kinds but `PLAYERS_ONLY`, and `BULLETS_ONLY`, the plants among
/// them. Liquids stop neither (flags 0x1001 without 0xAE f21, which no class bullet sets).
#[must_use]
pub fn stops_bullets(kind: u16) -> bool {
    BULLETS_ONLY.contains(&kind) || (collides(kind) && !PLAYERS_ONLY.contains(&kind))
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
            (hardness(1, 0), max_health(1, 0), max_health(1, 13)),
            (200, 150, 150)
        );
        assert_eq!((hardness(2, 0), max_health(2, 1)), (200, 50));
        assert_eq!(
            (hardness(3, 0), max_health(3, 0), max_health(3, 10)),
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
        assert_eq!((hardness(51, 0), max_health(51, 2)), (500, 600));
        assert_eq!((hardness(4, 0), max_health(4, 0)), (200, 50));
        assert_eq!((hardness(7, 0), max_health(7, 0)), (200, 175));
        for kind in [8, 9, 34, 106] {
            assert_eq!(
                (hardness(kind, 0), max_health(kind, 0)),
                (100, 1),
                "kind {kind}"
            );
        }
        assert_eq!((hardness(15, 0), max_health(15, 0)), (900, 10));
        assert_eq!((hardness(17, 0), max_health(17, 0)), (1_000, 10));
        assert_eq!((hardness(20, 0), max_health(20, 0)), (200, 40));
        assert_eq!((hardness(23, 0), max_health(23, 0x12_3456)), (500, 110));
        for kind in [10, 24, 55, 21, 25, 26, 52, 30, 59, 104] {
            assert_eq!(
                (hardness(kind, 0), max_health(kind, 0x80_8080)),
                (200, 50),
                "kind {kind}"
            );
        }
        assert_eq!((hardness(50, 0), max_health(50, 0)), (500, 350));
        assert_eq!((hardness(60, 0), max_health(60, 0)), (900, 175));
        assert_eq!((hardness(61, 0), max_health(61, 0)), (200, 175));
        for kind in [19, 65, 68, 69, 70, 71, 73, 80, 81, 83, 84, 86, 87, 95, 96] {
            assert_eq!(
                (hardness(kind, 0), max_health(kind, 0)),
                (900, 100),
                "kind {kind}"
            );
        }
        assert_eq!((hardness(105, 0), max_health(107, 0)), (900, 75));
        for kind in [152, 153, 155] {
            assert_eq!(
                (hardness(kind, 0), max_health(kind, 0)),
                (500, 150),
                "kind {kind}"
            );
        }
        assert_eq!((hardness(157, 0), max_health(157, 0)), (900, 200));
        // A kind the table does not name is stone, variants included.
        for kind in [0, 13, 14, 31, 999, u16::MAX] {
            assert_eq!(
                (hardness(kind, 0), max_health(kind, 0), max_health(kind, 12)),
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

    #[test]
    fn every_kind_the_client_registers_has_its_own_row() {
        // The 118 kinds `FUN_14056eca0` registers besides air (FACT, 2026-10-27), each in the
        // table, so none falls back to stone.
        let registered: [u16; 118] = [
            1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26,
            27, 28, 29, 30, 34, 35, 36, 37, 38, 39, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61,
            62, 63, 64, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 75, 76, 77, 78, 79, 80, 81, 82, 83,
            84, 85, 86, 87, 89, 90, 91, 92, 93, 94, 95, 96, 97, 100, 101, 102, 103, 104, 105, 106,
            107, 108, 109, 120, 121, 122, 150, 151, 152, 153, 154, 155, 156, 157, 158, 159, 160,
            161, 162, 171, 172, 173, 174, 175, 176, 177, 178, 179, 180, 181,
        ];
        let named: std::collections::BTreeSet<u16> = KINDS
            .iter()
            .flat_map(|(kinds, _, _)| kinds.iter().copied())
            .collect();
        let missing: Vec<u16> = registered
            .iter()
            .copied()
            .filter(|kind| !named.contains(kind) && *kind != RESOURCE_KIND)
            .collect();
        assert!(missing.is_empty(), "{missing:?}");
        assert_eq!(
            named.len() + 1,
            registered.len(),
            "no row names an unregistered kind"
        );
    }

    #[test]
    fn the_kinds_the_first_pass_left_out_take_the_client_s_values() {
        let both = |kind: u16| (hardness(kind, 0), max_health(kind, 0));
        // Path, desert rock, snow, deep snow, ice, ice floor, gold (both kinds), glass.
        assert_eq!(both(36), (500, 330));
        assert_eq!(both(22), (200, 200));
        assert_eq!((both(100), both(101)), ((200, 50), (200, 50)));
        assert_eq!((both(102), both(103)), ((200, 100), (200, 150)));
        assert_eq!(
            (both(79), both(108), both(18)),
            ((200, 60), (200, 60), (200, 60))
        );
        // Fake air, glowing and stained glass; the cave floors; the cornerstone base.
        for kind in [39, 56, 54] {
            assert_eq!(both(kind), (200, 30), "kind {kind}");
        }
        assert_eq!(
            (both(35), both(16), both(6)),
            ((200, 600), (200, 600), (200, 60))
        );
        // Sprouts, plants and the boat booster are as soft as the grass tufts; the plant of 64
        // is not.
        for kind in [62, 63, 173] {
            assert_eq!(both(kind), (100, 1), "kind {kind}");
        }
        assert_eq!(both(64), (200, 175));
        // Liquids of the unnamed kinds, and the base constructor's maximum where none is set.
        for kind in [67, 171, 179] {
            assert_eq!(both(kind), (900, 100), "kind {kind}");
        }
        assert_eq!(
            (both(75), both(159), both(57), both(174)),
            ((900, 10), (900, 10), (200, 10), (200, 10))
        );
        assert_eq!(
            (both(109), both(156), both(121), both(122)),
            ((200, 115), (500, 100), (200, 40), (900, 80))
        );
        assert_eq!(
            (both(37), both(38), both(74), both(154)),
            ((200, 1), (200, 1), (200, 100), (200, 200))
        );
        for kind in [5, 29, 76, 77, 78, 175, 177, 180, 181] {
            assert_eq!(both(kind), (200, 175), "kind {kind}");
        }
        for kind in [28, 89, 90, 91, 93, 94, 160, 161, 162, 172] {
            assert_eq!(both(kind), (200, 50), "kind {kind}");
        }
        // The two read by value: the spikes' hardness, 151's maximum.
        assert_eq!(
            (hardness(150, 0), hardness(150, 0x8), max_health(150, 0x8)),
            (200, 500, 150)
        );
        let max151: Vec<u32> = (0..6).map(|value| max_health(151, value)).collect();
        assert_eq!(max151, [100, 100, 200, 200, 100, 100]);
        // The tables the client loads: their fallbacks.
        assert_eq!((both(176), both(178)), ((200, 200), (900, 100)));
    }

    #[test]
    fn an_ore_s_hardness_and_health_follow_its_value() {
        // The values an adventure world holds (0 to 10, the two-level biome's 29 and 30) are all
        // of hardness 200: the block tool (300) and the attacks of power 200 mine them, a basic
        // attack (100) does not.
        for value in (0..=10).chain([26, 27, 29, 30, 33, 34, 1_000]) {
            assert_eq!(hardness(RESOURCE_KIND, value), 200, "value {value}");
        }
        let cycle: Vec<u32> = (11..=28)
            .map(|value| hardness(RESOURCE_KIND, value))
            .collect();
        assert_eq!(
            cycle,
            [
                250, 300, 400, 250, 300, 400, 250, 300, 400, 250, 300, 400, 250, 300, 400, 200,
                200, 400
            ]
        );
        // Shapestone, Formicite, Infinium, fire, the golden soul, cinnabar, ice, the somber soul.
        let max = |value| max_health(RESOURCE_KIND, value);
        assert_eq!(
            [
                max(0),
                max(1),
                max(2),
                max(3),
                max(4),
                max(9),
                max(6),
                max(7)
            ],
            [35, 80, 100, 130, 150, 50, 130, 150]
        );
        assert_eq!([max(29), max(30), max(33), max(34)], [50, 90, 100, 100]);
        // The value is the cell's material value: the data word's top byte does not enter.
        assert_eq!(max_health(RESOURCE_KIND, variant(0x4000_0001)), 80);
        // Kind 27 is not stone.
        assert_ne!(max_health(RESOURCE_KIND, 0), max_health(FALLBACK_KIND, 0));
    }
}

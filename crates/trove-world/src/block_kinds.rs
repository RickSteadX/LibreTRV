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
//! The terrain types (dirt, grass, stone, sand, canopy, glowing grass, hard dirt, hard stone) keep
//! a table by variant, the cell's material value (wire data bits 0 to 23), of a maximum health and
//! a primal block each (FACT, filled by `FUN_1405875d0`, read by `FUN_140587550` and
//! `0x140587580`; the same in 103-459): a variant past the table's end takes its last entry, and
//! one the table skips takes 100 and grey (`FUN_140587640`). So dragon grass, dirt and stone (2/5,
//! 1/4, 3/4) and tundra stone (3/6) break at 100, and dino and giantlands stone (3/15, 3/17) at
//! 600. On the rig on 2026-10-31 the 103-457 client broke each at that maximum but dragon stone,
//! which it did not reach (OBSERVED). A world tier from a world service scales the terrain types'
//! health (`FUN_140925a30`); troved's hub sends no such service, so its tier is 0 and nothing
//! scales (INFERRED, mining.md section 2.1).
//!
//! When a block breaks, the client's drop (`FUN_140584cd0`) gives the item the palette names for
//! its cell, else the primal block of its type ([`primal`]); the kinds of [`NO_ITEM`] give none
//! (FACT, `FUN_1405AE1F0` and the types' item slot +0x128).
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

/// One row of the table: the kinds, their hardness, their maximum health (a terrain type's slot
/// reads its table by variant instead, [`terrain`]).
type Row = (&'static [u16], u32, u32);

/// The client's block types by kind (FACT, mining.md section 2.1; every one of the 119
/// registrations of `FUN_14056eca0` read on 2026-10-27, with the type names the exe gives).
const KINDS: [Row; 44] = [
    // Dirt.
    (&[1], 200, 150),
    // Grass.
    (&[2], 200, 50),
    // Stone.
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
    // Hard stone.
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
/// is as soft but no plant, and the plant of kind 64 is harder. What a mount tramples is its
/// harvester's filter, whose hardness matches these and the booster, which
/// `crate::attack::converts` refuses.
pub const PLANTS: [u16; 6] = [8, 9, 34, 62, 63, 106];

/// The boat booster.
pub const BOAT_BOOSTER: u16 = 173;

/// The primal blocks, in the client's order (FACT, the item paths at `0x1410FC460`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Primal {
    /// Primal Red.
    Red,
    /// Primal Orange.
    Orange,
    /// Primal Yellow.
    Yellow,
    /// Primal Green.
    Green,
    /// Primal Blue.
    Blue,
    /// Primal Purple.
    Purple,
    /// Primal Grey.
    Grey,
}

impl Primal {
    /// The primal blocks in the client's order.
    pub const ALL: [Primal; 7] = [
        Primal::Red,
        Primal::Orange,
        Primal::Yellow,
        Primal::Green,
        Primal::Blue,
        Primal::Purple,
        Primal::Grey,
    ];

    /// The primal block's item (FACT, the same table).
    #[must_use]
    pub fn item(self) -> &'static str {
        match self {
            Primal::Red => "placeable/block/primal/red",
            Primal::Orange => "placeable/block/primal/orange",
            Primal::Yellow => "placeable/block/primal/yellow",
            Primal::Green => "placeable/block/primal/green",
            Primal::Blue => "placeable/block/primal/blue",
            Primal::Purple => "placeable/block/primal/purple",
            Primal::Grey => "placeable/block/primal/grey",
        }
    }
}

/// The kinds whose blocks give no item when they break (FACT): the sprout (62), which the client's
/// drop stops at its first gate (the list at `0x1413513D8`), and the plants (63, 64) and kinds 76,
/// 78, 175 and 179, whose type's item slot names none (`0x140288BC0`).
pub const NO_ITEM: [u16; 7] = [62, 63, 64, 76, 78, 175, 179];

/// The entry of a terrain type's table for `variant`, its maximum health and primal block, when
/// `kind` is a terrain type's (FACT, module docs; a kind the client does not register is stone).
fn terrain(kind: u16, variant: u32) -> Option<(u32, Primal)> {
    use Primal::{Blue, Green, Grey, Orange, Purple, Red, Yellow};
    const GAP: (u32, Primal) = (100, Grey);
    let registered = kind == RESOURCE_KIND || row(kind).0.contains(&kind);
    let kind = if registered { kind } else { FALLBACK_KIND };
    let dirt = |max| match variant {
        4 => GAP,
        0 | 3 | 5 | 6 | 8 => (max, Orange),
        1 | 9 => (max, Yellow),
        7 | 17 => (max, Blue),
        11 | 12 | 14 | 16 | 18 => (max, Red),
        13 => (max, Purple),
        15 => (max, Green),
        _ => (max, Grey),
    };
    Some(match (kind, variant) {
        (1, _) => dirt(150),
        (50, _) => dirt(350),
        (2, 5 | 11) => GAP,
        (2, 1) => (50, Purple),
        (2, 3 | 6 | 7 | 13) => (50, Red),
        (2, 8) => (50, Grey),
        (2, 10) => (50, Yellow),
        (2, _) => (50, Green),
        (3 | 51, 4 | 6) => GAP,
        (3 | 51, 12) => (1_200, Yellow),
        (3 | 51, 11..=14) => (1_200, Grey),
        (3 | 51, 1) => (600, Yellow),
        (3 | 51, _) => (600, Grey),
        (20, 0) => (40, Red),
        (20, 1) => (40, Yellow),
        (20, _) => (40, Grey),
        (30, _) => (50, Green),
        (104, _) => (50, Grey),
        _ => return None,
    })
}

/// The primal block a broken block of `kind` and material value `variant` gives when the palette
/// names no item for its cell, `None` for none (FACT, type slot +0x120: the index `FUN_14056eca0`
/// stores at +0x130, a terrain type's entry for the variant). The colour kinds (21, 23, 24, 36 and
/// dirt of value 19) take theirs by colour first (`FUN_1405AD570`).
#[must_use]
pub fn primal(kind: u16, variant: u32) -> Option<Primal> {
    if let Some((_, primal)) = terrain(kind, variant) {
        return Some(primal);
    }
    match kind {
        22 | 67 | 73 | 86 => Some(Primal::Red),
        83 => Some(Primal::Green),
        18 | 19 | 54 | 56 | 68 | 70 | 74 | 102 | 103 | 171 | 179 => Some(Primal::Blue),
        6 | 16 | 35 | 36 | 53 | 80 | 95 | 100 | 101 => Some(Primal::Grey),
        _ => None,
    }
}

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
        SPIKES_KIND if variant & HARD_SPIKES != 0 => 500,
        _ => row(kind).1,
    }
}

/// The spikes' kind (`$Block_Spikes_name`).
pub const SPIKES_KIND: u16 = 150;

/// The spikes' value bit that makes them 500 hard ([`hardness`]).
pub const HARD_SPIKES: u32 = 0x8;

/// The traps that do nothing while wire data bits 24 to 26 hold 7, switched off: the line, flame
/// and aimed turrets and the falling trap (FACT, exe 103-457, their behaviours' first test).
pub const SWITCHED_TRAPS: [u16; 4] = [152, 153, 155, 156];

/// A switched trap's data bits switched off ([`SWITCHED_TRAPS`]): wire bits 24 to 26 at 7.
pub const SWITCHED_OFF: u32 = 7 << 24;

/// The box of a cell of `kind` and data word `data` that a touch meets, its corners in the cell
/// (the type's slot +0x50, FACT `FUN_14056c550`): the spikes' floor half, or with wire data bits
/// 24 to 26 set their wall half, turned by the cell's quarter turn about its centre (FACT): the
/// half behind its front, the turned +z (INFERRED, the turn of `FUN_140918950` as
/// [`crate::dungeons::turn`]'s); any other kind's whole cube (INFERRED).
#[must_use]
pub fn touch_box(kind: u16, data: u32) -> ([f32; 3], [f32; 3]) {
    if kind != SPIKES_KIND {
        return ([0.0; 3], [1.0; 3]);
    }
    if data >> 24 & 7 == 0 {
        return ([0.0; 3], [1.0, 0.5, 1.0]);
    }
    let [x, _, z] = crate::dungeons::turn([0, 0, 1], (data >> 27 & 3) as u8);
    let behind = |front: i32| match front {
        1 => [0.0, 0.5],
        -1 => [0.5, 1.0],
        _ => [0.0, 1.0],
    };
    let ([x0, x1], [z0, z1]) = (behind(x), behind(z));
    ([x0, 0.0, z0], [x1, 1.0, z1])
}

/// Kind 151, whose maximum health its value decides (`FUN_140556740`).
const KIND_151: u16 = 151;

/// The maximum health of a block of `kind` whose material value (a cell's wire data bits 0 to 23)
/// is `variant`: the damage at which the client breaks it (FACT, module docs). The terrain types,
/// the resource block (27) and kind 151 read it by the variant.
#[must_use]
pub fn max_health(kind: u16, variant: u32) -> u32 {
    if kind == RESOURCE_KIND {
        return resource_max_health(variant);
    }
    // FACT, `FUN_140556740`: values 2 and 3 take 200, every other value 100.
    if kind == KIND_151 {
        return if (2..=3).contains(&variant) { 200 } else { 100 };
    }
    terrain(kind, variant).map_or(row(kind).2, |(max, _)| max)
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

/// The liquid kinds, whose type's second flag word (+0x1C) holds flag 0x2 (0x112 or 0x102; pain
/// air's 0x100 does not; FACT, the registrations of `FUN_14056eca0`, and the boat's liquid test
/// `FUN_14062f5c0` reads that flag alone): water, lava, plasma, chocolate, acid, balefire and milk
/// with their flowing kinds, pain water and pain lava.
const LIQUIDS: [u16; 16] = [
    19, 65, 67, 68, 69, 70, 71, 73, 80, 81, 83, 84, 86, 87, 95, 96,
];

/// Whether a block of `kind` is a liquid, whose cell a player's 0x26 names ([`crate::liquids`]).
#[must_use]
pub fn liquid(kind: u16) -> bool {
    LIQUIDS.contains(&kind)
}

/// The kinds whose type clears its walk byte (+0x34, read by vt+0x140): lava 67 and 69, pain
/// water 68, pain lava 73, pain air 74 and balefire 86 and 87 (FACT, the only clears, in the
/// registrations of `FUN_14056eca0`; the base type sets 1, `FUN_140557ff0`).
const NO_WALK: [u16; 7] = [67, 68, 69, 73, 74, 86, 87];

/// Whether a walk's straight try refuses a step onto a cell of `kind` ([`crate::walks`]; FACT,
/// `FUN_1407da0d0`).
#[must_use]
pub fn refuses_walk(kind: u16) -> bool {
    NO_WALK.contains(&kind)
}

/// The kinds besides the liquids whose type's second flag word (+0x1C) holds 0x10, which a block
/// converter's `Supported` filter replaces: air, 109, 159, 173 and 179 (FACT, exe 103-457
/// `FUN_140623d60` over the registrations of `FUN_14056eca0`; not the spikes). 14 of the
/// [`LIQUIDS`] hold it too (their +0x1C 0x112) and two do not (0x102, FACT the same
/// registrations); which kinds those two are was not paired, so all are taken (INFERRED).
const REPLACEABLE: [u16; 5] = [0, 109, 159, 173, 179];

/// Whether a converter's `Supported` filter takes a cell of `kind` over one of `below`'s kind at
/// height `below_y`: a replaceable kind (`REPLACEABLE`) over one that stops a player
/// ([`collides`]) above y 0 (FACT, `FUN_140623d60`).
#[must_use]
pub fn supported(kind: u16, below: u16, below_y: i32) -> bool {
    (REPLACEABLE.contains(&kind) || liquid(kind)) && below_y > 0 && collides(below)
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

/// What a cell of a kind stops, two bits a cell in a terrain's cache
/// ([`crate::ColumnTerrain::class_at`]). A walk stands only on a kind whose flags hold all of
/// 0x40E (FACT, `FUN_1407da2d0`, `FUN_1407da480`), where a player's collision takes any of them
/// ([`collides`]): the two differ on `PLAYERS_ONLY`'s kinds (INFERRED pairing, as
/// [`stops_bullets`]'s).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellClass {
    /// Stops nothing.
    Free,
    /// Stops a bullet, not a player: `BULLETS_ONLY`'s plants and decorations.
    BulletsOnly,
    /// Stops a player and nothing else, and a walk does not stand on it: `PLAYERS_ONLY`'s kinds.
    PlayersOnly,
    /// Stops a player and a bullet, and a walk stands on it.
    WalkSolid,
}

impl CellClass {
    /// Every class, by its two bits.
    pub(crate) const ALL: [Self; 4] = [
        Self::Free,
        Self::BulletsOnly,
        Self::PlayersOnly,
        Self::WalkSolid,
    ];

    /// The class of a cell of `kind`.
    #[must_use]
    pub fn of(kind: u16) -> Self {
        match (collides(kind), stops_bullets(kind)) {
            (true, true) => Self::WalkSolid,
            (true, false) => Self::PlayersOnly,
            (false, true) => Self::BulletsOnly,
            (false, false) => Self::Free,
        }
    }

    /// Whether it stops a player ([`collides`]).
    #[must_use]
    pub fn collides(self) -> bool {
        matches!(self, Self::PlayersOnly | Self::WalkSolid)
    }

    /// Whether a walk stands on it.
    #[must_use]
    pub fn walk_solid(self) -> bool {
        self == Self::WalkSolid
    }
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
        // A converter's air over dirt is supported above the world's floor only.
        assert!(supported(0, 1, 1) && !supported(0, 1, 0));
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
        assert_eq!(
            max_health(3, 0x01_0203),
            600,
            "clamped to the last entry, 17"
        );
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
    fn each_biome_s_terrain_gives_the_primal_the_client_drew() {
        use Primal::{Blue, Green, Grey, Orange, Purple, Red, Yellow};
        // As the 103-457 client drew them on the rig on 2026-10-31 (OBSERVED; dragon stone FACT
        // alone): grass, dirt and stone by biome.
        let biomes = [
            ([0, 0, 0], [Green, Orange, Grey]),    // highlands
            ([2, 2, 2], [Green, Grey, Grey]),      // peaceful
            ([1, 1, 1], [Purple, Yellow, Yellow]), // undead
            ([4, 3, 3], [Green, Orange, Grey]),    // fae
            ([6, 5, 5], [Red, Orange, Grey]),      // frontier
            ([7, 6, 7], [Red, Orange, Grey]),      // candy
            ([5, 4, 4], [Grey, Grey, Grey]),       // dragon
            ([12, 10, 15], [Green, Grey, Grey]),   // dino
        ];
        for (values, drawn) in biomes {
            let [grass, dirt, stone] = values;
            let got = [primal(2, grass), primal(1, dirt), primal(3, stone)];
            assert_eq!(got, drawn.map(Some), "{values:?}");
        }
        let others = [
            (100, 0, Some(Grey)),  // tundra snow
            (102, 0, Some(Blue)),  // permafrost
            (3, 6, Some(Grey)),    // tundra stone
            (3, 17, Some(Grey)),   // giantlands stone
            (20, 1, Some(Yellow)), // pirate sand
            (35, 0, Some(Grey)),   // the cave floor
            (27, 0, None),         // common ore
            (8, 0, None),          // a grass tuft
        ];
        for (kind, value, drawn) in others {
            assert_eq!(primal(kind, value), drawn, "{kind}/{value}");
        }
        assert_eq!(Primal::Green.item(), "placeable/block/primal/green");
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

    #[test]
    fn a_wall_spike_touches_with_the_half_behind_its_turned_front() {
        let wall = |turns: u32| touch_box(SPIKES_KIND, 1 << 24 | turns << 27);
        assert_eq!(wall(0), ([0.0, 0.0, 0.0], [1.0, 1.0, 0.5]));
        assert_eq!(wall(1), ([0.0, 0.0, 0.0], [0.5, 1.0, 1.0]));
        assert_eq!(wall(2), ([0.0, 0.0, 0.5], [1.0, 1.0, 1.0]));
        assert_eq!(wall(3), ([0.5, 0.0, 0.0], [1.0, 1.0, 1.0]));
        // A floor spike's lower half whatever its turn; a turret's whole cube.
        assert_eq!(touch_box(SPIKES_KIND, 3 << 27), ([0.0; 3], [1.0, 0.5, 1.0]));
        assert_eq!(touch_box(152, 1 << 27), ([0.0; 3], [1.0; 3]));
    }
}

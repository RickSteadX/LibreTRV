# World generation

The ground behind the hub's plaza (sections 1 to 5), the adventure worlds' ground, decorations, caves, ore,
dungeons and lots (sections 6 to 10) and the Sky Realm's ground (section 11): the facts trvd's generators rest on and what the official worlds hold, per
biome. The generators' design is in their module docs (`libretrv_world::worldgen`, `libretrv_world::adventure` and its
modules; fuller text: `git show 7d24e254:crates/libretrv-world/src/worldgen.rs` and `adventure.rs`). The design study
and the cost and test notes are whole in `git show 7d24e254:docs/worldgen.md`. Markers as in the docs.

## 1. The boundary

What a capture holds (OBSERVED, hub capture of 2026-10-21, mining.md 2.4): of the entry's 62 columns, 49
carry field 4 = 1 with field 5, each with cells of bit 30 or kind 23; 13 carry field 5 alone and no such
cell. The entry holds 315,977 bit-30 and 272,583 kind-23 cells, the 931 captured columns past it 93,673
and 79,919 more, so the protected area reaches past the entry (INFERRED); that file kept no owners. FACT
(mining.md 2.2, 2.3): the client damages no cell with bit 30, no block harder than 300 (kind 23 has
500), nothing in a column another id owns.

trvd's rule (`libretrv_world::worldgen::plaza`), at startup, over the entry's columns and those of
`world.map_columns`:

1. A column is protected when it applies an owner other than 0 or holds a cell with bit 30 or of kind
   23. The cells decide where a file lacks field 4.
2. The plaza is the 8-connected component of protected columns that holds the spawn's column (origin 48,
   64 for `HUB_SPAWN_COLUMN`), plus every origin the outside cannot reach in 4-connected steps (holes).
3. When the spawn's column is not protected (another hub, a synthetic entry), the plaza is the entry's
   columns, as today, with a warning.
4. Protected components away from the spawn's are generated over, and counted.

The seam runs along column edges. The plaza's records stop with its columns; the entry's captured block changes,
block-entity updates and spawn-burst entities in generated columns are left out (M9 counts them), and a manifest
origin that no source holds gets a generated column; an origin next to the plaza that the capture lacks is
generated, counted, and check-config warns of it.

## 2. The generator

A pure function of seed, plaza and position (`libretrv_world::worldgen::Generator`), deterministic on every run and
machine: a heightmap of value noise that meets the plaza's outer ground at the seam, its layers and light copied
from the plaza's edge (M5, M6). A change to the algorithm bumps the version in the profile id.

- Ground, for the seam: the top solid cell after skipping air and the small deco kinds 8, 9, 34 and 106, when it
  is unprotected and of a ground kind (1 dirt, 2 grass, 3 stone, 20 sand, 100 snow, 104 glowing grass). Without
  edge ground (synthetic tests): grass, three dirt, stone, all value 0 (the highlands variants), and air with
  light 0x0F. Data words keep bits 0 to 23 only, so no bit 30 and no rotation (FACT for the bit order, world.md
  2.1).
- Light: open air takes the copied air cell, solids 0 (OBSERVED: low nibble 15 in 29.9 of 35.5 million air
  cells, 0 in all but 60,798 of 141 million solid ones, s9 section 3).
- The tint: a fixed part's first sixteen floats are two fields at the chunk's 8 corners, first one field, then
  the other, corner `4 bx + 2 by + bz` (OBSERVED: neighbouring captured chunks hold the same values where they
  meet, M12), which the client takes into the chunk's look (FACT, research/protocol-map/world.md section 2.4).
  Copied, they broke the tint into squares at chunk edges (OBSERVED on a
  screenshot); a generated chunk takes them from `TintField`, which meets the plaza's corners.
- The biome look: a terrain kind's data word is a variant the client indexes (FACT, mining.md 2.1, health per
  variant), and the install's `placeable/block/natural/` items name one per biome (FACT),
  grass/dirt/stone: highlands 0/0/0, undead 1/1/1, peaceful 2/2/2, fae 4/3/3, dragon 5/4/4, frontier 6/5/5,
  candy 7/6/7, radiant 9/8/9, dino 12/10/15; tundra has stone 6 and snow (kind 100). The names match the exe's
  18 `biome_*` world types. The hub's generated ground copies the hub's own words.

## 3. Integration

libretrv-world's `worldgen` module and `ColumnSet::with_plaza`, and trvd's `HubModel::with_plaza`
(`crates/libretrvd/src/world/columns.rs`), whose module docs say how. Configuration: `world.map_beyond`
(`generated` by default; `captured` keeps the captured columns and the flat column past them) and
`world.map_seed` (an integer, 0 by default).

## 4. Tests

Synthetic: libretrv-world's `worldgen` and `columns` tests (the plaza, determinism, the seam, the recipe, one blob in
both variants) and trvd's `tests/map_stream.rs`.

## 5. Unknowns and measurements

Results, run by hand on a hub capture (`private_plaza_measurements`, now in
`git show 7d24e254:crates/libretrvd/src/world/columns.rs`; counts, heights and kinds only, OBSERVED):

- M1: the entry's 64 columns are 51 owned with protected cells and 13 neither; of the map-column file's
  931, 64 lie at the entry's origins, 64 more are owned with protected cells, 22 owned without, 292
  neither, and 553 hold no owner fields.
- M2, M3: 18 protected components; the spawn's has 68 columns (a 10 by 10 box, no holes), the other 17
  are 1 or 2 columns each, 5 to 13 columns from the spawn's, and are generated over. No plaza column has a
  neighbour the capture lacks. Of the entry, 51 columns stay and 13 are generated over; of the file, 17
  stay and 850 go.
- M4: the entry's manifest names 2 origins the entry lacks, both in the file; none is missing.
- M5: 659 edge cells, 461 with ground, at heights 73 to 85 (p10 82, median 83, p90 84): H0 is 83, the flat
  column's top. The edge cells without ground stand on kinds 6, 21 and 24 (the wall and its trim).
- M6: grass (kind 2) at depth 0, dirt (1) at depths 1 to 6, stone (3) from depth 7 and as the deep cell,
  kind 15 at y 0 and 1, kind 35 at y 2, stone at y 3; open air above the ground has sky light 15.
- M7: covered air spreads its light from 0 to 15, 0 the most common.
- M8: the plaza's 30 edge columns keep 1,719 cell columns of captured ground outside the wall (26 columns
  1 to 63 each, 4 whole), which a cut at the wall's foot (D1) would replace.
- M9: none of the entry's 5 block changes lies in generated ground; 519 of its 892 block-entity updates
  do and are left out; 107 of the 385 spawned entities stand there and are left out (72 name no cell).
- M10: every chunk height has one fixed part's colour and word among the plaza's chunks.
- M12: the plaza's chunks agree at every shared corner, side by side 1,840 of 1,840 and
  stacked 1,020 of 1,020, and the generated side of all 672 plaza faces against generated ground agrees
  too. Over all 14,896 chunks of the hub capture: 99.6 % of the sideways pairs agree, every stacked one;
  both fields spread over 0 to 1 (median 0.50 and 0.52), change 0.02 to 0.03 per corner sideways and up
  to 0.24 between two heights.
- Cost (release): the model in 0.07 s, the 693 columns within 192 blocks of the spawn encoded in 0.09 s.

- U1, answered by the client's code (research/protocol-map/world.md section 2.4): a chunk's
  fixed part is two groups of eight floats and a colour copied into the chunk's look, a byte that picks
  the default cells of a chunk without cells, a word and the cell count, which is only tested for zero;
  none of it decides whether a chunk is drawn (INFERRED), so copied fixed parts read like captured ones.
  The holes O7 found came from streaming (section 2.4 there: trvd never sent a column twice, and
  ignored the client's request for one). The floats are the tint, though, which copies broke into
  squares; generated chunks take them from the plaza's corners now (the tint, section 2 above).
- U2, UNKNOWN: whether the client uses the light word as sent, and what its upper 12 bits mean.
- U3, UNKNOWN: what anchors do; if they place ground clutter, generated land looks bare.
- U4, UNKNOWN: still water's data word and light (M11).
- U5, INFERRED: the wall is made of protected cells (M5, M8).
- U6, UNKNOWN: whether the capture holds the whole plaza (M2).
- U7, INFERRED: a manifest origin takes any column at its position.
- U8, INFERRED: the variant word sets a terrain kind's look (FACT for its health).
- U9, UNKNOWN: the cost in a debug build with several walkers.

- M11, not run yet (U4), water only: in S1's adventure-world columns (conn 255), kind-19 cells, their data words by
  count, light nibbles and the kinds below; kind 20's data words.

Decisions, built with their defaults: D1, the cut at column edges, not
at the wall's foot; D2, the captured surroundings stay as `map_beyond: captured`; D3, the relief (16 blocks up
and down, hills about 100 blocks apart, 48 blocks of gentle ground next to the wall); D4, no water and the hub's
own look; D5, old edits behind the plaza stay.

## 6. The adventure ground

Built for adventure worlds: `libretrv_world::adventure`,
whose `AdventureGround` makes every map column of a world of a tier, and `ColumnSet::adventure`, which puts it
behind a `ColumnTerrain` as the hub's generated ground is (section 3). The ground is a pure function of the world's
tier, seed and recipe version and the position; its profile id is `adventure/1 tier=... seed=... recipe=...`.

### What decides a block column

The zone the client's own layout gives the column's centre (`libretrv_world::zones`, the port of
[research/w2-zone-layout-and-map.md](research/w2-zone-layout-and-map.md) sections 3 and 4) gives its biome, and
the biome its ground. The map draws the same zones (w2 section 5), so the ground under every cell of the map is
that cell's zone's: parity by construction. The client's borders are not the straight Voronoi edges: it cuts each
cell's edges into points at most 20 blocks apart and moves each by a seed-free simplex warp of up to 10 blocks in x
and in z (FACT, `FUN_140952c40`, ported bit for bit; `ZoneLayout::warped_cell_at`), so every border is a wavy line
with features of about 70 blocks. A column takes the cell whose warped outline holds it, in every world kind; the
height blend below still measures straight distances to sites. OBSERVED, the Radiant Ruins capture: of the columns
the straight border gives the islands but the warped one the big island, 94.9 % are land, the big island's share;
of those it gives the other way, 30.7 %, the islands'.

- **Height**: each biome has a field, its base plus its relief times three octaves of value noise of its
  wavelength (the hub ground's noise, section 2), the rolling ground, plus its hills (`adventure::Hills`): where a slower noise of their own passes a level they rise over the rolling ground to
  their height, ridges rise along their crests where a third noise lies near 0, and where a cliff noise runs high
  they step in terraces of 12 blocks, each ending in a cliff of 9; where the hills' noise falls as far below the
  level's negative, dells sink, smoothly. Each noise is seeded by the world and the biome. The fields of the cells near
  a column blend: a cell whose site lies `e` blocks farther than the nearest weighs `smoothstep(1 - e / 96)`, so
  the blend reaches 48 blocks into each side of a zone border, on the line through the two sites, and the height
  is continuous across it. The block columns of one map column share their cells' sites, so a column and its
  cells read one by one agree to the bit. Within 12 blocks of the spawn the ground is flat at the spawn zone's
  base (84, the starting region's peaceful hills), ramping to the blend over 24 more. Heights stay within 8 and
  240.
- **Cells**: they follow the column's own zone, not the blend, so the surface switches on the client's border
  and nowhere else. From the top: the biome's surface; its soil down to 5 to 9 blocks (7 and a noise of ±2); its
  stone. Ground at most one block above the sea is sand (kind 20, value 1, the install's only sand), two blocks
  deep. Water (kind 19) fills the ground's hollows up to y 60, its top cell of value 0 and light 11, each below of
  value 16 (the install's `deepwater`, where the client swims at gravity −4) and 4 less light. The floor: bedrock
  (kind 15) at y 0 and 1, at y 2 in half the columns by a hash, then one cell of kind 35, then stone. Air above is
  `AIR_CELL`, light 15.
- **The two-level biome** (w2 section 9): its upper level, grass of value 9 over giantlands stone, lies near y 129;
  where a noise of its own falls below its threshold, and along its zones' borders, its sub-biome takes the
  ground: the lower level, giantlands stone near y 66. Measured on our noise (five Uber 12 worlds, 70,924 columns
  8 blocks apart), the lower level holds 23.8 % of the biome's columns. Near its zones' borders the sub-biome
  holds the ground, 16 blocks in, so the fields its neighbours blend with hold none of its cliffs.

The biome table (ours, but for the cells, which are the install's natural blocks of each biome, FACT, section 2;
the official surfaces are OBSERVED, below). Base, relief and wavelength are the rolling ground's; the hills'
height, dells' depth, wavelength, level, rise (the noise past the level over which they reach their height),
ridges' height and cliffs' share (the cliff noise's level lies 0.4 less this) are the hills', every terrace 12
blocks:

| Biome | Base | Relief | Wavelength | Hills: height, dells, wavelength, level, rise, ridges, cliffs | Surface, soil, stone |
|---|---:|---:|---:|---|---|
| sea (the edge ring) | 40 | 6 | 128 | none | sand, sand, stone 0 |
| highlands | 98 | 12 | 112 | 40, 0, 160, 0.15, 0.4, 30, 0.5 | grass 0, dirt 0, stone 0 |
| peaceful hills | 84 | 6 | 128 | 54, 18, 96, 0.37, 0.3, 0, 1.0 | grass 2, dirt 2, stone 2 |
| cursed vale | 90 | 12 | 96 | 36, 10, 144, 0.15, 0.35, 20, 0.3 | grass 1, dirt 1, stone 1 |
| fae forest | 94 | 14 | 96 | 36, 0, 128, 0.10, 0.4, 0, 0.15 | grass 4, dirt 3, stone 3 |
| desert frontier | 82 | 8 | 96 | 32, 10, 128, 0.15, 0.15, 0, 0.6 | grass 6, dirt 5, stone 5 |
| permafrost | 104 | 6 | 128 | 50, 0, 144, 0.36, 0.3, 20, 1.0 | snow (kind 100), tundra dirt (kind 102), stone 6 |
| candoria | 102 | 14 | 48 | 50, 0, 144, 0.20, 0.35, 10, 0.7 | grass 7, dirt 6, stone 7 |
| dragonfire peaks | 104 | 14 | 144 | 60, 0, 192, 0.10, 0.45, 40, 0.5 | grass 5, dirt 4, stone 4 |
| radiant ruins | 92 | 12 | 96 | as the cursed vale's | grass 9, dirt 8, stone 9 |
| saurian swamp | 66 | 8 | 96 | 30, 0, 160, 0.30, 0.3, 0, 0.3 | grass 12, dirt 10, stone 15 |
| sundered uplands, upper / lower | 129 / 66 | 3 / 3 | 96 / 72 | none | grass 9, stone 17, stone 17 / stone 17 |

The rolling ground's relief over its wavelength stays small, so its steps are a block or none; the hills' flanks
step two blocks and more here and there and their terraces end in cliffs. Before the hills the ground was the
rolling field alone, its relief 3 to 18: trvd's surfaces spread 8 to 17 blocks from their tenth percentile to
their ninetieth, their highest 10 to 27 above the median, with no step over two blocks, where the official
worlds' spread 7 to 41 and peak 24 to 95 above it, with cliffs.
Measured with a scratch probe on trvd's own ground (six worlds of tiers 0 to 15, every sixth block column of
each, land only), as the private measurement reads the official ones, the surfaces' tenth percentile, median,
ninetieth and highest, and the steps between neighbours of a block or none and of nine or more:

| Biome | trvd, W7d | Official (OBSERVED) |
|---|---|---|
| highlands | 92, 99, 122, 174; 97.1 %, 0.66 % | 92 or 93, 99 to 108, 115 to 133, 139 to 172; 96.7 to 97.0 %, 0.6 to 0.8 % |
| peaceful hills | 82, 85, 97, 156; 98.6 %, 0.69 % | 64 to 74, 83 or 84, 88 or 89, 140 to 142; 97.4 to 98.3 %, 1.1 to 1.7 % |
| desert frontier | 74, 84, 109, 170; 97.4 %, 0.53 % | 67 to 86, 78 to 93, 87 to 116, 102 to 188; 96.6 to 97.1 %, 0.4 to 0.9 % |
| permafrost | 100, 104, 110, 167; 98.8 %, 0.52 % | 100, 104, 107, 153; 98.1 %, 0.9 % |
| candoria | 96, 103, 121, 165; 98.3 %, 0.49 % | 99, 102 to 104, 114 to 119, 155 to 160; 93.3 to 96.2 %, 0.9 to 1.3 % |
| cursed vale | 82, 91, 113, 153; 97.1 %, 0.24 % | none captured |
| fae forest | 89, 97, 117, 140; 98.4 %, 0.14 % | none captured |
| dragonfire peaks | 98, 106, 146, 211; 96.3 %, 0.64 % | none captured |
| saurian swamp | 64, 69, 85, 133; 99.4 %, 0.01 % | none captured |

The zone borders hold no step of their own: on lines across tiers 0, 3 and 15, at most one step in twenty at a
border is steeper than two blocks (the unit tests), the cliffs of the hills either side fading with the blend.

### What the official worlds hold

OBSERVED with the env-gated `crates/libretrv-tools/tests/private_ground.rs` (`TRV_PRIVATE_GOLDEN`), run by hand
on S1, c1 and the capture of 2026-10-26, counts and heights only. Per biome, the zones of one biome
path together; the surface is a column's highest cell of a ground kind or water:

- Surfaces: the highlands of three worlds lie at a median of 99 to 108 (tenth percentile 92 or 93, ninetieth 115 to
  133), the peaceful hills at 83 or 84, the frontier at 78 to 93, the tundra at 104 (snow on 93 % of it), the
  candy biomes at 102 to 104, the two-level biome at 128 to 131 and 63 to 69. One candy biome lies on nothing at
  27 % of its columns: they show the bedrock.
- Under the surface: the first stone lies a median 7 or 8 blocks down in every land biome (tenth percentile 4
  or 5, ninetieth 10 or 11). The candy biomes' underground is coloured blocks (kind 21) to the bedrock; trvd's
  candy ground has the install's candy stone instead.
- Steps between neighbouring surfaces: one block or none at 92 to 98 % of the pairs, two or fewer at 95 to 99 %,
  nine or more (cliffs) at 0.4 to 1.7 %; 4.0 % in the two-level biome. The surfaces per biome, the tenth
  percentile, median, ninetieth and highest, are in the table above (the
  zones of value-1 grass in two captures are a hub's, not the cursed vale's).
- The sea: its water's top lies at y 60 in three worlds; the capture's sea is 20 blocks deep at the median (14
  at the tenth percentile, 41 at the ninetieth), on sand two deep (97 % of its floor). Its top water cells hold
  value 0 and light 11, and the cells below value 16 and light 7, 3 and then 0; value 16 under the top holds in
  all five worlds read, the Drowned World of 2026-11-01 among them (`adventure::water`). Elsewhere water lies in
  ponds one block deep, at their own heights.
- The floor, in every world: bedrock at y 0 and 1; at y 2 bedrock in 49 to 51 % of the columns and kind 35 in the
  rest; at y 3 kind 35 where y 2 is bedrock, else the biome's stone. Air two blocks above the surface holds light
  15 (some with upper bits set, U2).
- Borders (w2 section 8): the official ground's switch wanders a few blocks about the client's border, within
  4 blocks of it at 57.5 to 62.1 % of the crossings. trvd's switches on it.

### What stays ours or the server's

No overhangs but a cave's mouth. Trees and decorations came with W5 (section 7), caves and ore with W6 (section
8). The official two-level biome's upper level overhangs its lower one; trvd's is a heightmap with cliffs. The
hills' shapes are ours: the official generator's are the server's, and trvd matches what the goldens count, not
their shapes. The client's alternate biomes (zone f20) stay unused, as in the official worlds.

### The spawn shrines

`libretrv_world::adventure::shrines`, the official server's outposts. Every official adventure world's 8 starting
zones carry `startingzone` and `peaceful` and each names a `biome/gen/target_outpost_<biome>` list (OBSERVED, 6 of
6 worlds in three goldens); s1 shows two whole shrines and its map two type-6 records, so INFERRED one shrine a
starting zone, the world spawn one of them. The install ships no pad (FACT): each is the dungeon archive's
`shrine/<folder>/spawn_pad_01`, read in place from `world.dungeon_archive` as a one-piece kit.

- **The pad** (FACT, the archive): 41 × 44 × 41, its plug at local (0, 5, 0); stone steps from y 0 to 7 rising three
  cells over its ground, about 31 blocks across at the bottom and 27 at the walking floor (the top of y 7); carves
  around them from y 5 to 8 and over the box at y 43; two radiant torches; the beam
  (`placeable/deco/tutorial_tower_beam`, kind 59) at y 32 over the plug; three updraft sources. Its objects: the
  biome's adventure giver, the Outpost Merchant, the catastrophe pentapod, the biome's workbench, the Loot
  Collector, the armor forge, the Rejuvenation Station, the Rally Blade, the personal chest, the how-to sign and a
  sign record; the Highlands pad adds the tutorial Qubesly and the donation bench. The pads differ by an anchor or
  two (the peaceful one has no giver and no workbench, the Sundered Uplands' a buff merchant in the giver's place).
- **Which pad** (data/kits.yaml `spawn_shrines`): trvd's starting zones are all peaceful hills (section 6), so a
  peaceful starting zone takes its tier's outpost, as the official worlds' starting zones hold: Highlands from Novice
  (OBSERVED; Adept and Elite INFERRED), Frontier from Master and Candy from Uber 1 (OBSERVED in one world each; Uber
  9's eight mixed biomes INFERRED as Candy). Each has its adventure giver. Any other starting zone takes its biome's
  pad, else the fallback, the Highlands'. The peaceful pad itself has no giver (FACT) and is not drawn.
- **Where it stands**: the spawn's shrine with its plug on the spawn's column, its floor the plateau, turned 180°
  (OBSERVED, the fitted shrines of six worlds); each other starting hex's on its site, else its centre, turned by a
  draw (ours; OBSERVED, another world's second shrine turned a quarter), its floor the median ground around it and
  its ramp as a land dungeon's (section 9), inside its hex's cell with the clear margin. As every kit, its plug
  stands one cell over its floor.
- **Its ground and cells**: flat at its floor under its footprint, easing back around it; no plant, decoration, cave
  mouth, surface ore, lot or wild mob beside it. Its cells take the place of the ground, colours as structure, every
  block protected and with the no-item bit as the Sky Realm's arrival's (OBSERVED there, UNKNOWN on a land shrine);
  an upward updraft source lifts its air current as in the Sky Realm (section 11). The world map lists it as an
  outpost (type 6) at its beam (ours). The profile id names the shrines (`shrines=<digest>`); version 17 brought
  them, so a stored world of version 16 is made anew.
- **The arrival**: the spawn's column tops out at the beam, which stops no player, so a player arrives on it and
  falls about 24 blocks onto the floor. OBSERVED: s1's first move stood at the shrine's centre about a block under
  its beam, falling; INFERRED that the official arrival began on the beam. The respawn and the void's rescue go to
  the same spawn.
- **Its objects** stand as the world's (form A), turned with the pad, each NPC creature running its brain as the
  official server bore them (docs/flows.md, Spawn shrines); one anchored under the walking floor (the
  Qubesly) stands on it (ours). The sign record and event NPCs are left out. trvd serves the giver, born with its offer in its 0x336 s1.0
  as the client's prompt needs (FACT; docs/flows.md, Adventures), the workbench and the donation bench, the Loot Collector, the Rejuvenation Station and the personal
  chest, and the Outpost Merchant, the pentapod and the armor forge as stores, born with the official catalogs
  data/merchants.yaml holds (docs/flows.md, Merchants). The Rally Blade, the how-to sign and the Qubesly stand as
  decoration.
- **Without the archive** no shrine stands, and the spawn keeps its plateau (ours).

## 7. Trees, plants and decorations

Code: `libretrv_world::adventure::decorations`. What grows
on an adventure world's ground is the install's environment blueprints (`blueprints/e_*.blueprint`), written into
the map columns as their voxels' cells, as the official worlds write their trees.

A blueprint voxel of type 18, 21, 54, 55 or 56 writes a cell of that kind, data `0xRRGGBB`, light 0; glass and
glow carry wire bit 29, which gives no item, as every official one has it ([research/drops.md](research/drops.md)
section 1). Two more types stand in the Radiant Ruins' blueprints alone (FACT, the install): an updraft source
(158) keeps its colour, which is its strength, its flags and bits 29 and 30, and still water (19) its turn, both
turned with their decoration (section 11).

### What the official worlds hold

OBSERVED with the env-gated `private_growth_of_the_official_worlds` in `crates/libretrv-tools/tests/private_ground.rs`
(`TRV_PRIVATE_GOLDEN` and `TRV_INSTALL`), run by hand on S1, c1 and the capture of
2026-10-26, counts only:

- Above the ground lie mostly kind-21 cells: 574,400 of S1's highlands' cells above their surfaces, then kinds 6
  and 23, which build structures. The small models (kinds 8, 34, 159 and others) are 0.006 to 0.046 cells per block
  column.
- 99.8 % of the kind-21 cells above S1's highlands hold a colour some `e_` blueprint's voxel has, its colour read
  as `0xRRGGBB` with the blueprint decoder's red as the high byte; read the other way, 0.1 %. So a tree's cells are
  its blueprint's voxels, kind its type and data its colour.
- Objects (6-connected cells above the surfaces, 20 cells or more) matched to the blueprint whose colours cover
  90 % of their kind-21 cells and whose size and colour set lie nearest: in the highlands of three worlds, 1,033 of
  1,222 are of the `e_f_` family (trees, pine trees, small trees and rocks; 75 of them match a test piece of one
  rock's shape and colours, counted as the rock), 17 per 10,000 block columns; the
  peaceful hills grow `e_fl_` trees and rocks (6 per 10,000); the candy biomes `e_candy_prop_` trees, mint sticks
  and ice cream (6); the frontier `e_d_` rocks, ribs, skulls and cacti (5); the hub of Shadows Eve `e_u_` and
  `e_a2_u_` trees (9.5). The tundra's objects are mostly of kinds 23, 6 and 18 (5 of 106 matched, an ice plume),
  and no blueprint matched the two-level biome's.
- A blueprint's origin is its attachment point: the `e_f_` trees reach 6 to 9 blocks below it, their roots.

### Plants

A plant is a model cell: grass (kind 8), bushes (9), flowers, stones and pebbles (34) and reeds (106), each
model a value of its kind, as the install's `placeable/block/smalldeco/` items name them (FACT: highlands grass
kind 8 value 0, peaceful grass 8/10, undead grass 8/1, highlands flowers 34/0, the candy stones 34/24 and 34/25,
and so on).

- **The record** (FACT, the chunk reader `FUN_14094f170`, research/protocol-map/world.md section 2.1): a chunk's
  tail holds its block entities, each a cell's place in the chunk (three zigzag varints, 0 to 15) and a body of a
  length; for each, the client looks up the cell's block type, makes the type's object (its vtable +0x158) and
  reads the body into it with the reflection reader, or skips the body when the type makes none. A model is drawn
  from that object.
- **The official worlds** (OBSERVED, all five goldens): all 59,787 model cells of their map columns carry a block
  entity on their cell, and all but the 72 fishing pools' (kind 179) the empty body, the single byte `1E`. The
  plants stand on the cell above the surface, on their biome's grass, their data bits 27 and 28 holding the four
  turns about equally, most in the sky's light. Per block column: highlands grass 1.24 to 1.33 % and flowers 0.59
  to 0.62 % (three worlds); peaceful grass 1.49 to 1.54 % and bushes 0.25 to 0.27 %; frontier pebbles 1.19 to
  1.39 % and a grass of value 19 0.44 to 0.55 %; candy stones 0.26 to 0.32 % each and gumdrops 0.02 to 0.04 %;
  the two-level biome's radiant grass and flowers 0.40 % each and its own grasses 0.21 to 0.27 %; the hub of
  Shadows Eve's undead grass 1.3 to 2.1 %. The tundra grows none.
- **trvd** (biomes.yaml `plants`): those plants at those shares where a capture holds the biome, the `smalldeco`
  items of the biome elsewhere (ours). A column's own draw picks at most one; it stands above the surface but on
  the shore, under the sea or within the spawn's plateau, a turn drawn too, light 15, and its chunk gets a block
  entity on it with the body `1E` (`ChunkRecords::encode`, `ColumnData::set_records`). A row that names a prefab,
  as the Sky Realm's moon bulb `[63, 0, 0.00004, plant/bulb_moon]`, gives its block entity the body
  `08 <length> <path> 10 00 1E` (OBSERVED, 38 of 38 moon bulbs). A decoration's cell takes a plant's place, and
  its block entity goes with it. A plant is a block for the instance, as a captured column's
  model cells are.

s9 section 5 had left the tail's form UNKNOWN because it read the columns two bytes off
(research/protocol-map/world.md section 2.2, fixed since). The old goldens' columns that the earlier redaction
kept are whole: their model cells carry their block entities as the new capture's do.

## 8. Caves and ore

Code: `libretrv_world::adventure::underground` (caves), `libretrv_world::adventure::ore` (one ore generator for
every biome and the Sky Realm), and the ore's drop in `libretrv_world::drops`. Under an adventure world's surface
run caves, and the resource block lies in nodes, buried, on the caves' walls and on the ground, some with souls
mixed in.

In a release build a column takes 1.3 to 1.9 ms to make and about 0.5 ms to encode.

### What the official worlds hold

FACT: kind 27 is the resource block (`$Block_Resource_name`, research/w3-world-data-and-content.md section 4), and
the client registers the models of its ores by the cell's value (`FUN_140454310`, through `FUN_140453990`): 0
common, 1 uncommon, 2 rare, 3 fire, 4 star (`ore_star_00` alone), 5 recipe, 6 ice, 7 the somber soul (one model,
`ore_darksoul_face`, which the client also falls back to for a `spawnondestroy` block without a texture,
`FUN_14056b490`), 8 sky, 9 cinnabar, 10 cryptic, 11 to 22 the later ores, 23 to 25 the builder's box, chest and
vault, 26 nitroglitterine, 27 veridium, 28 the bard's (`ore_bard_top` and `_side`), 29 and 30 the two-level
biome's upper and lower ores, 31 to 33 three of the highest tiers'. The install has items of nine of them,
`item/crafting/ore_{common,uncommon,rare,fire,ice,sky,cinnabar,gl_upper,gl_lower}`. Its English texts name them
and say where they lie, and nothing by tier: Shapestone (common, value 0), "purple, ... found on or below the
surface in most Trovian Adventure Worlds"; Formicite (uncommon) "on or below the surface"; Infinium (rare) "found
in most biomes"; Primordial Flame (fire) "found within Shapestone, Formicite, and Infinium veins" and "in Neon City
and the Dragonfire Peaks"; Glacial Shard (ice) "only within Permafrost zones"; Crystallized Cloud (sky) "only in
the Sky Realms".

The souls (FACT): of the install's twelve `item/crafting/*soul*` items, two come from ore. The Somber
Soul (`crafting/darksoul`) is "found in ore veins in the Cursed Vale biome", "rarely when mining ores" (its item's
and its guide's texts), and its model is value 7's. The Golden Soul (`crafting/goldensoul`) is "found rarely
within ore nodes in most biomes", and "can appear rarely in any ore vein in Trovian adventure worlds" (a quest's
text); the client counts "Somber Souls Mined" and "GoldenSouls Mined" beside its mined Cinnabar, Primordial Flame,
Glacial Shard and Crystallized Cloud (metrics 0x3F to 0x44, `FUN_1408136d0`), and the Luxion lands take both as
`donation/ore_darksoul` and `donation/ore_goldensoul`. The others come from vaults, caches, trophies and crafting
(Lunar, Titan, Shadow, Divine, Ashen, Irradiant, Phoenix, the depths' and the stellar). That value 4, the star,
is the golden soul's ore is INFERRED: no install table ties an ore value to an item, but the official worlds hold
value 4 as the texts place the golden soul (below).

OBSERVED with the env-gated `private_underground_of_the_official_worlds` in
`crates/libretrv-tools/tests/private_ground.rs` (`TRV_PRIVATE_GOLDEN`), run by hand on S1, c1 and
the capture of 2026-10-26, counts and depths only; the adventure worlds of zone levels 0, 0, 3, 5 and 12, per
biome, a depth counted from the column's highest ground cell:

- **Ore**: 0.007 to 0.028 cells per block column in the land biomes, fewer in a frontier (0.004), the spires
  (0.002) and the neon city (0.001); at a median 14 to 30 blocks down (the two-level biome 64, its lower level),
  at the ninetieth percentile 21 to 60; in clusters (6-connected) of a median 1 or 2 cells, at the ninetieth
  percentile 3 to 17, the largest 9 to 67. In the worlds of level 0 all of it is common, but for cinnabar
  (value 9) in one world's second highlands (5 %) and its spires (35 %). In the worlds of levels 3, 5 and 12,
  63 to 75 % common, 4 to 30 % uncommon, up to 15 % rare, 1 to 28 % fire, up to 2 % star; the tundra adds 7 %
  ice, the two-level biome 4 % of value 29 and 8 % of value 30. No ore cell carries a block entity.
- **Souls** (a scratch probe, the ore's 6-connected clusters of whole worlds): value 4 lies in 2.4 to
  3.9 % of the clusters of three worlds above Novice (14 of 574, 16 of 412 and 15 of 560), mixed into a cluster
  of other ore in 43 of 46 cases, one cell in each but for three clusters with two; in the three Novice worlds
  one cluster of 3,777 holds it. Value 7 shows nowhere: no golden holds the cursed vale.
- **Caves**: covered air, an air cell under its column's highest ground cell, holds 0.6 to 10.1 % of the land
  biomes' ground (the spires 0.1 %, the neon city 0.3 %, the two-level biome 25 %, its upper level over its
  lower one), at a median 11 to 24 blocks down, at the ninetieth percentile 15 to 48, at light 0 in 65 to 100 %
  of its cells. Caves, 6-connected covered air of 8 cells or more, number 3.2 to 11.6 per 10,000 block columns,
  and 47 to 100 % of them open to the sky: one of their cells lies beside or under a cell above its column's
  ground.
- **Where the ore lies** (the same measurement, which counts the ore above the surface too):
  0.006 to 0.018 ore cells per block column in all; in the land biomes 9 to 37 % of them stand on the ground
  (above its highest ground cell), 15 to 40 % line the caves' walls (beside covered air) and 45 to 57 % lie
  buried. Per 1,000 block columns, 0.35 to 1.65 clusters stand on the ground, of a median 1 to 4 cells, reaching a
  median 1 or 2 blocks above it (OBSERVED with a scratch probe); 0.4 to 4.6 line cave walls, of a median 2 to 5
  cells, the largest 15 to 49; 0.7 to 3.6 are buried, of a median 1 cell.
- **Surfaces** (`private_ground_of_the_official_worlds`, the same goldens): the biome's grass tops 63 to 94 % of
  the land biomes' columns, stone 1 to 29 % and soil up to 14 %.

### The ore generator

One generator makes every ore node, in the land worlds and in the Sky Realm. Each biome's row of data/biomes.yaml
names its `ore`: its values (or the tier's mix), its fire share, its soul and its layers of nodes. A zone without a
layer has no ore, as an official zone without a `biome/gen/ore_*` layer has none (OBSERVED in the Radiant Ruins).

- **A node grows by a star walk of pairs.** From its seed, walks of `walk` steps start at the layer `start`. Each
  step stamps its cell and one of its four horizontal neighbours, then moves to one of its 18 face-or-edge
  neighbours inside the band. The node stops at its cap or after `budget` stamps per cell of the cap, so about half
  of the nodes stop short. Its cells replace the ground's own (grass, dirt, stone) and, on the surface, fill air.
- **Size:** a fixed cap (the sky's 35) or a geometric cap of a mean (the land's).
- **Placement:** per 64-block square, candidate seeds at random block columns. A candidate within `spacing` of one of
  higher priority is dropped, and the candidates' count is solved so that `rate` nodes per 1,000 eligible columns
  stay. The result depends on no order. A surface seed stands on a column's top, a buried one `depth` under it, a
  wall one on a tunnel's wall. A buried node's cells show only in solid ground, a wall node's only on the wall. A
  surface node's cells above the ground stand on the ground or on more ore, unless its layer `hang`s.
- **Node size option:** `ore.node_scale` in data/tuning.yaml (1, the official size), or a world's
  `world.ore_node_scale`, 0.25 to 8. At a scale `s`, a cap holds `s` times the cells and a mean is `s` times as
  large; the walks, the band and the spacing grow by the cube root of `s`, each rounded up by the chance of its
  fraction. Nodes stand as often as at 1, up to the most their spacing leaves room for (the sky's 0.55 per 1,000
  columns at 8), so ore per column grows with `s`. A scale other than 1 is in the ground's profile id (` ore=2`).

The model's shape is fitted to the Radiant Ruins capture's 975 nodes (OBSERVED).
`private_sky_of_the_official_worlds` measures the official world's ore and trvd's for the same seed and the same
2,430,976 block columns:

| Sky ore (cap 35, budget 1.2, band [-2, +1], start -1, walk 3, rate 1.34, spacing 12) | Official (OBSERVED) | trvd |
|---|---|---|
| nodes of 20 cells or more (26-connected) per 1,000 natural tops of the islands' zone | 1.41 | 1.39 |
| their cells p10, median, p90; share at 35 | 29, 35, 35; 51 % | 30, 34, 35; 49 % |
| their layers | 3 or 4 | 3 or 4 |
| ore cells; tops of ore | 29,941; 1.0 % | 32,983; 0.9 % |
| nearest seed | 11 or more | 12 or more |

The model makes the top layer too thin and none of the 35-cell nodes' lone cells (0.44 a node, OBSERVED). The land
layers (surface, buried, wall) are INFERRED: section 8's goldens are gone from the machine, so their sizes and rates
are fitted through the model to the numbers above. Measured on two worlds of trvd
(`caves_and_ore_lie_where_they_belong`, 36,864 block columns each), the land ore is 0.012 to 0.014 cells per block
column, 20 to 23 % on the ground, 24 to 31 % in cave walls and 46 to 56 % buried, in 6-connected clusters of a
median 2 cells and a p90 of 5 or 6, with 1.2 to 1.5 clusters touching the ground per 1,000 block columns; the
official worlds' are 0.007 to 0.028, 9 to 37 %, 15 to 40 % and 45 to 57 %, clusters of a median 1 or 2 and a p90 of 3
to 17, and 0.35 to 1.65 on the ground per 1,000. `private_underground_of_the_official_worlds` prints each biome's
26-connected nodes for the next land capture to re-fit the land rows.

### What stays ours

The carving, the mouths and every rate and shape but the sky ore's. The official caves' generator is the server's;
trvd matches what the goldens count, not their shapes. The two-level biome's overhang, and the cave harvesting
layer the official zones name (research/w3-world-data-and-content.md section 5), stay out.

## 9. Dungeons

An adventure world's dungeons are kits of pieces assembled by the client's generator's rules
([research/w11-dungeons.md](research/w11-dungeons.md), `libretrv_world::dungeons`) and placed by trvd's own rules
(`libretrv_world::adventure::dungeons`, all ours):

- Each hex of the layout whose zone is a biome's, outside the starting region, holds dungeons by its biome's row
  (data/biomes.yaml `dungeons`): from the row's first tier on, a large dungeon at the row's chance, then 0 to 5 lair
  sites by the row's weights, each a recipe lair at the row's share (two a hex at most, while a recipe design is
  left) or else a lair. A value is the biome's own where its captures reach the line, else today's (0.5, one site
  at 0.5, recipe lairs drawn among the lairs): Frontier, Candy and Dragon (but its empty share) have their own,
  from the Shadows Eve weeks, Highlands its lairs, mostly from Novice, and its recipe share, from those weeks,
  Peaceful the Lost Isles', Tundra its recipe share, and Novice Highlands has no large dungeon. The kit is
  one of its biome's: those of the folder `world.dungeons` names, each in the biome its name says, and of the
  dungeon archive, or trvd's own lairs from the install's blueprints without either, and the captured lairs of
  `world.lairs`, each in the biome its name's first word says (outposts in none), held by its own box. A hex draws its
  designs without repeats, a design first, then one of its variations. Each is assembled with a seed of the hex (up
  to three tries): the large dungeon at the hex's site; a lair at the first of up to 8 points drawn evenly in the
  hexagon about the site where its footprint stays 6 blocks clear of the hex's other dungeons, its boss spot 92
  blocks or more from the large dungeon's plug, and the natural ground under it and around it rises and falls by 16
  blocks at most (tuning.yaml `dungeons`). Each one's root's plug lies one cell above the median natural ground
  around its footprint, read 2 and 4 blocks out (OBSERVED: within 1 block for 22 of 34 matched official records).
- With `world.dungeon_archive`, the dungeon archive's `lair` and `shrine` kits load too, each named by its path
  (`lair/candy/cookie`), in its land folder's biome, with its path's class (data/kits.yaml). A kit stays out of every
  draw, placeable by name only, without a biome or boss spot, with the five-star tag 77, as an archive kit with a
  piece that did not load, as a copy of an earlier source's kit, as a room, Pinnacle or lobby of the Shadow Tower
  (data/shadow_tower.yaml), which places them itself, or where data/kits.yaml leaves it out (the owner's, `*_test`,
  `*_debug`). An event's kits (data/kits.yaml `events`: the Shadows Eve pumpkin lairs, the Snowfest trees
  and present lair, the Sunfest and Bunfest kits) are drawn only while `world.live_events` names the event, none by
  default, each Snowfest tree then in its own land's biome. A `world.dungeons` kit whose name gives no biome takes its
  parent folder's (`giantlands`), and an absent `Quantity` means 100 (FACT). With the archive, trvd matches each
  captured lair by its cells, when it loads, to the lair, recipe lair or crowd lair of its biome (else of none) one
  of whose pieces it holds at 90 % or more, the piece's best quarter turn and place found by a vote of its cells of
  the lair's rarest colours (data/kits.yaml `cut_lairs`); the lair is then drawn as a variation of that kit's
  design, of its class, and left out or an event's as that kit is, and the log names each match. The kits are the
  work of the game's developers and of the players and builders the archive's CONTRIBUTORS.md credits; trvd reads
  them from the configured folder and never redistributes them.
- It stands only inside its hex's cell, 3 blocks around its pieces included, so no two dungeons meet and each stands
  in its zone. A site on the shore or in the sea, or whose median ground around it lies there, a dungeon whose ramp
  (below) reaches the spawn's plateau, or one past the world's height holds none.
- Within its pieces' footprints the ground lies flat at its floor, the cell under the root's plug: higher ground is
  cut down to it and lower ground raised, and eases back to the natural ground over 8 to 24 blocks around them: the
  ramp is half the largest step from the floor to that ground. Where two dungeons' ramps meet, the ground blends
  their slopes, each ruling its own edge, and steps more than either alone: two floors 32 apart and 6 blocks apart
  step 8 a column at most (ours; whether the official server levels the ground there is UNKNOWN). Steep ground beyond that stays steep. Within 3 blocks of the
  pieces the ground holds its own cells only: no cave or ore at any depth, no plant and no decoration (ours). The
  pieces' cells take their places over the ground; a carve's cell and a spot tag's are air, and, at and under the
  floor, so is every cell of a block column between its lowest and highest block or carve that no piece writes, over
  all the pieces (FACT, the client's stamper records carves but not tags; OBSERVED, 99.3 % of those cells under the
  official ground are air and none is terrain); below and above that the ground stays. A lair cut from a captured
  world gets no such fill: its air there is already its carves (ours). So the flat floor is the ground's, and the
  rooms under it are dug out by this rule; under some surface plates (sandworm, faetemple) it opens a large cavern
  walled by natural ground. A colour voxel (21, 24) becomes kind 23 and the kinds every official cell marks get wire
  bit 29, as in the official dungeons, so only a blast breaks a wall and it gives nothing
  ([research/drops.md](research/drops.md) section 1). A kit's dirt and stone stand as hard dirt and hard stone (kinds
  50 and 51, 500 hardness where theirs is 200, so the block tool cannot break them), as 78 % and 99.3 % of those
  voxels do in the official lairs (OBSERVED); a Shadow Tower room keeps them, the official tower's being UNKNOWN.
  Every cell keeps its voxel's fourth byte in wire bits 24 to 28, its quarter turn turned with its piece; a voxel an
  entity record stands on (a trap, decoration or plant) stands with the record as its block entity, beside the
  plants' in the chunk, but stations, NPCs, signs, portals and LEDs (kinds 5, 7, 61, 76, 77, 94) are left out with
  theirs, as are the unnamed kinds 66, 72 and 82 until a capture shows them drawn; small spikes
  are hard (value 8) and turrets on.
- A biome whose row gives `air` (the Sky Realm's islands, section 11) places its lairs in the air instead: the hex's
  count by the row's weights, each a design not yet used in the hex, at up to 8 points of the hexagon, its record (its
  boss spot) at a height drawn from the row's deciles, its root's plug where that puts it, no floor and no ramp. Only
  the spawn's hex holds none; it keeps inside its cell with 3 blocks around it, 6 blocks from the hex's other lairs and
  within the world's height, with no natural ground over it. Its cells take the place of whatever they meet, and the
  fill runs between each block column's lowest and highest cell, as the exe's stamper's does; ground, ore, plants and
  decorations stand around it unchanged. A row with `mobs: false` stands no mob at its dungeons' spots:
  such a dungeon wakes 64 blocks off (tuning.yaml `dungeons.standing_reach`), so its teleporters stand wherever a player
  sees it, and places its pieces' stations as the server's objects once; it is not cleared by a boss, its end coming
  from its quest (`libretrv_world::dungeon_runs::end_marks`, `Registry::end_dungeon_quest`): its completion portals on
  its tag 8, and the world's quest marker stamped on top of its pieces' box, centred, as one change kept in the world's
  edits. A tag 10 is a prism's spot (`Spot::Prism`), air like every spot.
- The world map's list (`worldmapdungeon`) holds the dungeons within 6 rings of the spawn's hex, each of its class's
  type (FACT: a lair 2, a recipe lair 3, a crowd lair 5, a large dungeon 1): a lair's, a recipe lair's or a crowd
  lair's record at its boss spot, the roster's (its first tag 4, else its first tag 3; OBSERVED, the official record
  stands at the quest chest's cell), a large dungeon's at its root's plug. A boss leaves its class's chest
  (biomes.yaml `props.chests`): a recipe lair's `chest_quest_recipe`, whose loot tags have no rows yet, so it gives
  trvd's one gear piece.

With the private kits, 170 of the 173 kits that read assemble. With the three private folders, all 37 cut lairs of a
biome match a kit (OBSERVED: each the kit it was cut from), 3 of them recipe lairs, 4 Shadows Eve pumpkins and one
the crowd lair, in 7.5 s unoptimised, and the Novice, Adept, Master and Uber 2 worlds of the private test hold 95,
105, 84 and 74 dungeons in those rings, where they held 37, 39 and 40 with `world.dungeons` alone before the rows
(`crates/libretrv-world/tests/it/dungeons.rs`, gated on `TRV_DUNGEONS`, the archive's and the cut lairs' folders
joined by `TRV_DUNGEON_ARCHIVE` and `TRV_LAIRS`, counts only), holding 6 to 9 M cells at about 25 bytes a
cell; it gives each biome's lairs and large dungeons a hex beside its row's, the lair sites' points refused, by why,
and with every event live each biome's event kits in its draw. A ground keeps its dungeons' cells up to tuning.yaml's
`dungeons.cells_budget` (4 M cells, ours), the least recently read going first and the one being read always kept.
The ground's profile names a digest of the kits, the rows, the tuning and how the ground places its dungeons
(`PLACING_VERSION`), so stored edits sit on the ground they were made on. A world without kits keeps its ground and
its profile as before.

Tests: the assembler's rules (`crates/libretrv-world/src/dungeons/tests.rs`); a ground with made-up lairs: a flat floor
in their footprints, the column agreeing with a cell read alone, the boss's spot in the room's air over a carve,
nothing growing on it, the same dungeons each time, and a ground without kits unchanged
(`adventure::tests::dungeons_stand_on_a_flat_floor_with_their_cells`); no cave, ore or decoration within 3 blocks of
their pieces (`nothing_natural_digs_or_grows_inside_a_dungeons_footprint`); a made-up cellar's rooms under the floor
in air, a carve anchoring its column, the ground under and beside it kept, and no fill off a ground or for a captured
lair (`a_dungeons_rooms_under_its_floor_are_air_and_the_ground_stays_around_them`); a dungeon's floor at the median
natural ground around it, and a lair's ground under and around it rising and falling by 16 blocks at most
(`a_dungeons_floor_lies_at_the_median_ground_around_it`); a dungeon's edges easing back to the natural ground, and
two dungeons' edges blending in bounded steps (`a_dungeons_edges_ease_back_to_the_ground_around_it`); a
hex's large dungeon, its recipe lair and a lair once no recipe design is left, each inside its cell, apart and on its
own floor, the lairs alone in Novice, fewer beside the large dungeon with the gap, and none over steep ground but
where the tuning allows it (`a_hex_holds_its_large_dungeon_and_lair_sites_by_its_biomes_row`); a wall, a kit's stone
and dirt, hard, and a tree's cells as the client is sent them
(`a_dungeon_wall_and_floor_reach_the_client_with_the_no_item_bit_and_a_leaf_does_not`), and a tower room's stone kept
(`a_parts_barricades_turn_to_air_when_its_quest_ends_and_the_other_parts_stand`); a lair's traps turned and its
decoration, with their records beside the plants', and no station
(`a_lair_s_traps_and_decorations_stand_with_their_records_beside_the_plants`); a made-up archive's lairs in their
biomes and an event's kits only while it is live
(`an_archives_lairs_stand_in_their_biomes_and_an_events_kits_only_while_it_is_live`); made-up cut lairs, one holding
an archive kit's two pieces, turned and moved, standing as its variation, one of its pumpkin only at Shadows Eve
(`a_cut_lair_is_drawn_as_a_variation_of_the_kit_it_holds_and_a_cut_pumpkin_waits_for_its_event`); trvd's own lairs
from the install standing in a world; in trvd, an admin's made-up recipe lair on the map as one at its tag 3, its
boss leaving the recipe chest (`an_admins_recipe_lair_shows_on_the_map_at_its_boss_and_leaves_the_recipe_chest`).

## 10. Cornerstone lots

The plots of an adventure world stand on lots of its ground (`libretrv_world::adventure::lots`), counted per biome in
the goldens' seven adventure worlds (144 lots, counts only):

- A share of each zone's map columns are lots, the starting zones' or the biome's of data/biomes.yaml: some 9 % in
  the starting zones, 0.9 to 2.4 % in the biomes, none in Sundered Uplands (OBSERVED, each zone's `cornerstones`
  layer). Two lots never share an edge (5 pairs of the 144 do), which spaces the starting zones' lots as the
  goldens do and the biomes' only roughly (INFERRED there; the counts are in `lots`' docs). None lies on the
  spawn's plateau, near a dungeon or on its ramp, on the shore or in the sea.
- A lot is 51 cells of the cornerstone base (kind 6) under its floor (OBSERVED, every lot) and air over it, but for
  the decorations standing beside it that reach over it (OBSERVED in 25 of 81 free lots, 15 of 23 in the
  highlands). Its floor lies at the median of its ground, its base a block under the ground around it (OBSERVED,
  the median over 82 plots). Its plot stands on the edge over the lowest ground outside (OBSERVED: 58 of 79
  plots), and the instance takes the plots with the ground.

The Sky Realm's lots are section 11's. The ground's profile names the shares' digest. Tests: `adventure::tests::a_novice_worlds_lots_are_pits_of_the_cornerstone_base_each_with_its_plot`
and, a claim there end to end, `a_plot_of_a_generated_world_takes_a_claim_and_its_lot_comes_back_at_the_pick_up`.

## 11. The Sky Realm

The Radiant Ruins world, kind 12 on the wire, joined from the atlas's `sky` item (OBSERVED, one capture of client
103-473; the research notes are kept outside the repository). Its layout is the official one
(`libretrv_world::worlds::Recipe::sky`): hexes of 115 with jitter 1.0, noise 300, a ring pick by draw, and three
zones, the big island (`biome/radiant_bigisland`, weight 1), the islands (`biome/radiant01`, weight 10, off the
map) and the arrival's hex fixed at (0, 0). With no ring zone the world has no edge; it streams to ±8,192, the
client's seed warm-up clamp (OBSERVED columns to z 4,256).

Its ground (`libretrv_world::adventure::sky`, profile `sky/4`) is air of light 15 over the void: no bedrock, sea,
cave or floor, and nothing below y 26. The arrival island is the dungeon archive's
`poi/e_g_start_adventure_radiant` read in place, its origin at (64, 76, -64), turned twice, hardened as a kit and
every cell protected (bits 29 and 30). That is OBSERVED exact: its kinds' counts (10,598 hard stone, 2,993
structure, 503 hard dirt, 160 glass, 24 updraft sources), its 1,627 island tops and its five stations, spawned as
their interactive forms at y 99. Players stand at y 99 in the spawn column [64, -1, -64]; the map shows an outpost
at (63, 107, -65). Without the archive a stand-in of the island's size (an ellipse of 1,632 columns, its top at 95,
ours) takes its place, with no station. The arrival's hex holds nothing else.

The rest is natural ground (`adventure::sky::land`), by each zone's biome row (`sky` in data/biomes.yaml). No noise
of the exe's library explains it and no natural island repeats (OBSERVED), so the shapes are ours and the numbers
the capture's:

- **Islands** (`radiant01`): candidate centres fall on 128-block squares, about one per 6,100 columns; one within 22
  blocks of a candidate of higher priority is dropped, and one whose centre lies in another zone makes none. Each
  draws its area and its level from deciles, and its outline is a disc bent by harmonics of 2, 3 and 4 lobes and a
  noise. Its top is its level with a relief of about ±2, 2 lower at the edge and 1 lower one column in; its
  thickness is 2, 6, 10, 11 and then 12 by columns from the edge, with lumps of about ±5, at most 24. Grass about a
  third of the thickness deep (1 to 8) lies on stone, with dirt patches on top. An island's cells stand only in its
  zone's columns, so islands stop at the zone's warped border.
- **The slab** (`radiant_bigisland`): one per clump of the zone's hexes, filling it to its warped border. Its top
  lies near 102 with a slow relief; its underside is a bowl, 6 thick at the border, a block deeper per block inward
  for 15 blocks, then half a block, to 42, swelling slowly by up to about ±40 % and ragged with spikes. Grass 1 to
  12 deep lies on stone.

The private measure (`private_sky_of_the_official_worlds` in `crates/libretrv-tools/tests/private_ground.rs`) reads
the official columns and trvd's for the same seed and block columns (2,430,976) with the same measures; an island is
a 6-connected piece of ground of 1,000 cells or more, natural without hard stone:

| Measure | Official (OBSERVED) | trvd |
|---|---|---|
| terrain below y 20; lowest | none; 26 | none; 26 |
| empty columns: islands, big island, arrival | 66.1 %, 0.1 %, 91.5 % | 63.7 %, 0.0 %, 93.9 % |
| islands per zone column | 1 per 7,170 | 1 per 7,222 |
| nearest centre p10, median, p90 | 24, 49, 76 | 27, 48, 79 |
| area deciles 10 to 90 | 462, 909, 1,147, 1,445, 1,883, 2,187, 3,032, 4,100, 6,000 | 424, 692, 1,123, 1,448, 1,742, 2,410, 3,034, 4,104, 6,765 |
| roundness deciles 10 to 90 (%) | 53 to 79 | 52 to 76 |
| level deciles 10 to 90 | 66, 104, 108, 117, 124, 130, 135, 141, 167 | 60, 90, 106, 117, 124, 131, 136, 154, 177 |
| top p90 − p10 in an island, deciles 10 to 90 | 2 to 6 | 3 to 6 |
| top steps 0, ≤ 1, ≥ 5 | 80.9, 97.1, 0.1 % | 77.5, 99.0, 0.2 % |
| underside steps 0, ≤ 1, ≤ 2 | 30.5, 73.4, 92.4 % | 34.0, 74.9, 90.8 % |
| thickness median (p10, p90) at 0, 1, 2, 3, 4+ from the edge | 2 (1, 5), 6 (2, 11), 9 (4, 15), 10 (5, 16), 12 (7, 17) | 2 (2, 3), 6 (2, 10), 10 (5, 15), 11 (6, 16), 12 (7, 18) |
| thickest column per island, deciles 10 to 90 | 18 to 24 | 18 to 24 |
| stacked island columns; gap median | 8.6 %; 26 | 12.2 %; 29 |
| slab top p10, median, p90 | 94, 101, 108 | 95, 101, 108 |
| slab thickness p10, median, p90, max | 12, 36, 59, 67 | 13, 34, 56, 67 |
| slab underside steps 0, ≤ 1, ≥ 5 | 37.9, 71.0, 2.6 % | 28.6, 67.1, 2.9 % |
| top cells: grass, dirt, ore | 91.2, 5.8, 1.0 % (and 1.6 % stone) | 93.8, 5.4, 0.9 % |

The capture's island centres and footprints are not trvd's: only the statistics are.

On the natural ground:

- **Ore** (section 8's generator, the `radiant01` row's one layer): Crystallized Cloud (value 8) alone, in mounds of
  at most 35 cells sunk into the islands' grass and dirt tops, their top layer a block over the ground, hanging over
  an edge where they meet one; 1.34 per 1,000 grass- or dirt-topped columns of the islands' zones, no two seeds within
  12 blocks. None on the big island or the arrival's hex: only the islands' zone names `biome/gen/ore_sky`.
- **Plants** on the grass of both zones, per natural column: radiant grass 1.34 %, the two flowers 0.37 and 0.17 %,
  turned at random, and a moon bulb (kind 63, its block entity naming `plant/bulb_moon`, as all 38 seen) in 0.004 %.
- **Cornerstone lots** on the big island alone, 9.9 % of its map columns (OBSERVED: 164 lots), within 2,048 blocks of
  the spawn (ours: the plots are a fixed list). Each is the land worlds' pit of 51 cells of the cornerstone base
  (section 10), its floor a block under its ground's median (OBSERVED: the base's top a median 2 under the ground
  around it), on ground at every column read.

What stands on it (OBSERVED, every built shape of the capture fits a blueprint the install or the archive holds):

- **Trees, rocks and pillars** (section 7): the install's eleven `e_radiant_*` trees, rocks, water rocks and
  pillars, weighted by the 1,536 seen, no `tree_06`, in both zones alike. One stands at most a grid square, on
  natural grass or dirt, its base on the ground within a block, under open sky, in its zone and out of the lots;
  density 17.3 drawn leaves about 15.1 standing per 10,000 natural tops against 15.7 seen. A water rock's still water
  stands in it and pours (the water, below).
- **The Dark Heart lairs** (section 9, the `radiant01` row's `air`): only the archive's six `lair/radiant` kits
  (`medium_islands`, `refuge`, `ships`, `temple`, `tower`, `water`), equal designs, 0, 1 or 2 a hex of the islands'
  zone by the weights the 21 hexes streamed whole held (9, 9 and 3), none in the arrival's hex; each at a point of
  its hex, its record (the boss's tag 3 or 4, where the map's type-2 record stands) at a height drawn from the 70
  records' deciles (54 to 181), turned at random, in the air with no floor or ramp. Its cells fill whole spans of its
  block columns, as the exe's stamper does, so it cuts an island it meets; one with natural ground over it is
  refused. No mob stands in it (`mobs: false`): the boss's tag holds the Dark Heart, tag 10 its prisms, tag 7 its
  teleporters, standing whenever a player is within 64 blocks, and tag 8 (the refuge alone) its completion portals
  at its quest's end, when the archive's `poi/red_x` (29 × 29 × 6, upright) is stamped on top of it, centred, in one
  change that stays. Its stations (the wings chassis of `medium_islands`' hollow underground) stand as objects once
  it first wakes. INFERRED: the quest's box is the layout's, the marker's base just over its highest cell; the
  marker's colours stand as the palette's nearest. Without the archive there is no lair.
- **The air currents** (`adventure::sky::lift`): once everything stands, every upward source (kind 158) gets kind
  159 in the air above it, its value the source's strength less one and one less each cell up, until the value runs
  out, a cell that is not air or the world's top, each cell with the empty block entity (OBSERVED, 5,881 of 5,881
  runs). A pillar's sources carry bits 29 and 30, a kit's bit 29.
- **The Dark Heart** (`libretrv_world::dark_hearts`, tuning.yaml's `dark_heart`): an awake lair stands
  `quest_spawn_trigger_radiant` at its boss spot's cell + (0.5, 0, 0.5) with its spawn quest (0x1EE: every tag-10
  cell and its turn, 45 s; its region the lair's box; its marker `poi/red_x`). The Loot key or a hit stands
  `gameplay/radiantprism` on every tag-10 cell at once, each at health 1 and broken by any hit, its loot its prefab's
  tags'. 45 s after the start, whatever broke, each living player within 64 blocks gains 46 experience before
  `xp.slowdown`, `QuestRewardsGranted` names the cell + (0.5, 0, −0.5), the refuge's completion portals and the red X
  stand, the map marks the lair, and the prisms left go 40 ms later (OBSERVED, both runs: 101 and 84 prisms, ends at
  44.98 and 45.00 s). An ended Dark Heart stays ended while the world lives (INFERRED), and a lair whose Dark Heart
  runs stays awake (ours).
- **The Radiant Giants** (biomes.yaml's `radiant01` `residents`, mob_tiers.yaml's `fixed`): the islands' one mob,
  `npc/giant_radiant`, at its own numbers whatever the world's level (health 184,999, level 8, stats 0 and 1 12, 6
  7,170.29, 12 22.49; OBSERVED on all 77 births), alone on island grass or dirt with nothing over it, none on the big
  island and none within 24 blocks of a lair's footprint, with its zone's `radiant` tag. 45 % are born affixed, drawn
  1.5 times as large (0x2E f4 and 0x2A), a few of those with a brute's or an agile one's numbers. A killed giant comes
  back 5 minutes later (ours: none came back within 76 s, OBSERVED).
- **The loot** (loot_tags.yaml, loot.yaml's `gear.worlds` and `blocks`, mob_tiers.yaml's `experience`): a prism gives
  a Radiant Shard (110 of 110) and a Radiant Cache 1 time in 100 (ours, 1 of 110). A giant's kill gives 115
  experience before `xp.slowdown` (28 of 28), one cube of 18, 20, 22 or 24 shards (only even stacks seen), a Radiant
  Cache at 18 % (5 of 28), its trophy at 1 % (ours, none seen) and one piece of the Sky Realm's own rarity row,
  Legendary 71 and Relic 29 (20 and 8 of 28), never below its 0x4E f8. A broken radiant plant gives Glim 44 % of the
  time (39 of 89), and a Sky ore cell its Sky ore and the Golden Vale egg fragment 0.72 % of the time (1 of 139).
  Test: `dungeon_runs::the_sky_realms_giants_plants_and_ore_give_its_loot`.

| Measure | Official (OBSERVED) | trvd |
|---|---|---|
| giants per islands' block column | 1 per 19,000 (INFERRED, 103 column records) | 1 per 19,028 |
| nearest other giant, median | 46 | 55 |
| affixed at birth | 23 of 51 | 45 % |

| Measure (same block columns) | Official (OBSERVED) | trvd |
|---|---|---|
| updraft sources per 10,000 block columns | 24.4 | 22.2 |
| air current runs p10, median, p90 | 43, 112, 145 | 30, 97, 132 |
| runs to y 255; into an island's stone | 87.1 %; 0 | 84.1 %; 0.7 % |
| decorations per 10,000 natural tops | 15.7 | 15.1 |
| lairs a hex of the islands, 0, 1, 2 | 9, 9, 3 of 21 | 19, 24, 10 of 53 |
| lair records' heights p10, median, p90 | 77, 133, 164 | 84, 139, 168 |

The runs are shorter where trvd's islands stand higher (the level deciles above).

**The water** (`libretrv_world::adventure::sky::water`, tuning.yaml's `sky_water`): at generation, the still water of
the water rocks and the lairs pours by the run-time flow's rules (data/liquids.yaml's water), settled at once. A cell
over open air falls (kind 65, data 24) to the first block or out under `y` 0; a resting cell feeds the open cells
beside it a level lower, from 8 beside still water and 7 beside a fall's foot down to 1, but only toward the nearest
drop within 4 blocks when one lies there (INFERRED: the official levels 1 to 7 lie a cell deep on the ground in like
numbers, as channels lay them, where an even sheet lays more of the low levels). A pour stays within 40 blocks of its
springs and lays 4,096 cells at most (ours, past the official 36 blocks and 3,264 cells). One still cell in 1,000 is a
fishing pool instead, `placeable/fishingpools/water/normal_mix` with its item's body (OBSERVED 6 pools among 6,335
still cells, each in a rock's water; which pool is ours, the bodies masked). Ours: no still cell forms between two
still sides, and where two pours cross the higher form stands. The rule's digest is in the ground's profile id
(` water=`). Test: `a_spring_falls_spreads_and_pours_off_an_edge`.

| Water (same block columns) | Official (OBSERVED) | trvd |
|---|---|---|
| still cells; flowing cells | 6,335; 104,233 | 4,522; 126,865 |
| falls of 8 cells or more per 10,000 natural tops; to `y` 0 | 9.9; 413 | 11.6; 576 |
| their lengths p10, median, p90, most | 18, 33, 135, 199 | 18, 43, 145, 208 |
| flowing cells a cell deep on a block, levels 1 to 7 | 3,632 to 2,840 | 3,067 to 4,275 |

While players play, in the hub, the adventure worlds and the Sky Realm (`libretrv_world::grow`, tuning.yaml's
`turf`; not where players build, ours): within 32 blocks of each living player (a radius) and 16 up and down, a grass
cell under a solid one turns to the grass block's paired dirt at 0.087 a minute and a dirt cell under air to its
paired grass at 0.13 a minute, the pairs by block value from the land biomes' rows (grass 9 over dirt 8 here; dirt
under a cave's air turns too, ours). The turns are the world's edits, told in one block change a tick (every 250 ms).
OBSERVED: 5,431 and 117 turns, the farthest change 33 blocks away and 18 below to 16 above the player, at those rates (5,345 over 61,514 covered cell-minutes,
110 over 850 bare ones), kept in the columns sent later. trvd leaves the cells marked no-item or protected, the
protected areas and the lots alone (ours). Test: `ground_rules::covered_grass_turns_to_dirt_and_bare_dirt_to_grass_at_the_tuned_rates`,
which measures 243 and 158 turns against the 235 and 165 its rates give. A player who falls below y 0 is put back
where it last stood (`libretrv_world::void_rescue`, ours; no fall in the capture). Test:
`ground_rules::a_player_below_the_world_is_put_back_where_it_last_stood`.

Two of the capture's 14,509 map messages are no column (OBSERVED): each is a `WORLD_MAP_DATA` whose 21,664-byte body
is all zeros, the same length both times, in the middle of a batch of whole columns, and the client went on (all
other columns decoded, no reconnect). The redactor does not blank bodies, and the frames around them read whole, so
they are the official server's (INFERRED: an unfilled buffer, not a 473 form). trvd sends nothing like them.

Tests: `the_sky_realm_lays_out_the_official_worlds_zones` in trvd's protocol tests,
`the_atlas_sky_item_takes_a_player_of_its_power_rank_to_one_sky_realm` in `crates/libretrvd/tests/world_change.rs`,
`the_sky_realm_is_air_but_its_arrival_island`, `the_sky_realm_floats_islands_and_a_slab_over_the_void`,
`the_sky_realms_islands_hold_mounds_of_sky_ore_and_the_big_island_its_lots` and
`the_sky_realms_lairs_stand_in_the_air_and_its_sources_lift_air_currents` in `libretrv_world::adventure`,
`a_sky_lair_stands_its_teleporters_without_mobs_and_its_quest_end_marks_it` and
`a_dark_heart_started_by_the_loot_key_stands_its_prisms_and_ends_at_45_s` in
`crates/libretrv-world/tests/it/dungeon_runs.rs`,
`a_radiant_giant_carries_its_fixed_numbers_and_stands_alone_on_island_grass` in
`crates/libretrv-world/tests/it/mobs.rs`, `a_dark_hearts_quest_and_prisms_spawn_in_the_official_form` in trvd's
protocol tests, and `warped_borders_stay_near_the_straight_ones_and_leave_no_gap`
in `libretrv_world::zones`. The private measure takes the install (`TRV_INSTALL`) and the archive's `poi` folder
(`TRV_DUNGEON_ARCHIVE`) for the table above.

# World generation

The ground behind the hub's plaza (sections 1 to 5), the adventure worlds' ground, decorations, caves, ore,
dungeons and lots (sections 6 to 10) and the Sky Realm's ground (section 11): the facts trvd's generators rest on and what the official worlds hold, per
biome. The generators' design is in their module docs (`libretrv_world::worldgen`, `libretrv_world::adventure` and its
modules; fuller text: `git show b002672c:crates/trove-world/src/worldgen.rs` and `adventure.rs`). The design study
and the cost and test notes are whole in `git show b002672c:docs/worldgen.md`. Markers as in the docs.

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

**The captured plaza** is the default (`world.hub_plaza: captured`, since 2026-12-06): the 2026-12-05 hub's winter
plaza is not the blueprint's (OBSERVED: 46.6 % of the plaza's cells match it; of the entry's 236 spawns 111 stand on a
marker of their prefab, stations 51 of 60, NPCs 35 of 97, portals 7 of 17, the rest 18 of 62; 97 of the blueprint's
226 markers have no spawn).

**The plaza blueprint** (`libretrv_world::hub_plaza`, `world.hub_plaza: blueprint`; the default from 2026-12-04 to
2026-12-06). With `world.dungeon_archive`, the plaza is the archive's `poi/e_g_start_cs` (127 × 39 × 128 cells, 203
station and NPC markers), read in place and written over the 8 × 8 columns its box covers, origin (63, 83, 64),
unturned: its slab's top at 83, the ground height `H0`, and its raised square at 84 under the spawn (63, −1, 64)
(INFERRED from the October and November entries: the box fills their plaza's columns, x 0 to 127, z 0 to 127). Colour
voxels become kind 23, every cell protected with bits 29 and 30, as the captured plaza's; air fills its box where it
holds nothing; the rest of a covered column keeps its ground under 84. The other protected columns are generated over.
The entry's spawns: one of a marker's prefab stands on that marker, facing its way, keeping its captured parts; one of
the old plaza's look (signs, decorations, banners, arrows) is left out; any other NPC or station stands on the nearest
free floor cell within 24 blocks (ours). The markers no spawn took are the hub's objects, those of a prefab the install
lacks left out. `trvd check-config` prints the counts and whether the spawn stands (OBSERVED on both entries: 126 and
121 spawns on markers, 129 on the floor, 38 and 39 left out, 82 and 87 markers placed, the spawn standing). Without
the archive, or with `world.hub_plaza: captured` or `map_beyond: captured`, the plaza is the captured one, with a log
line.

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
- The season's row: data/hub_ground.yaml (`libretrv_world::hub_ground`, its header the rules) gives the relief, the
  soil, the decorations, the lots and the tint's noise by the plaza edge's ground cell; the hub's world names its
  season's biome (FACT, the 2026-12-05 entry: `hub/winterhub_center` over tundra). `default` (any other ground) is
  gen/1's ground. `winter` (snow, M13) has a fitted relief; snow over permafrost down to the exe's soil tree, stone
  under it; the five ice blueprints the capture holds, written whole into the ground as the official stamper does
  (OBSERVED: its spikes stand whole on ground that rises a block under them), each on ground within a block of its
  origin's, with weights fitted so the placed mix is the observed one; lots, 8.1 % of the map columns within 18 of
  the plaza (the reach is ours), no two sharing an edge, 51 cells of the cornerstone base under a top at the median
  of the ground outside but at most a block over its lowest side, the plot on that side, which the hub instance
  takes as its plots; decorations stand out of the lots and may reach over them (OBSERVED: 37 of 73 lots); and the
  tint fields as value noise over the plaza's values, blended in over 4 corners. The install's blueprints come in
  at startup; without them the ground grows none.
- The biome look: a terrain kind's data word is a variant the client indexes (FACT, mining.md 2.1, health per
  variant), and the install's `placeable/block/natural/` items name one per biome (FACT),
  grass/dirt/stone: highlands 0/0/0, undead 1/1/1, peaceful 2/2/2, fae 4/3/3, dragon 5/4/4, frontier 6/5/5,
  candy 7/6/7, radiant 9/8/9, dino 12/10/15; tundra has stone 6 and snow (kind 100). The names match the exe's
  18 `biome_*` world types. The hub's generated ground copies the hub's own words.

## 3. Integration

libretrv-world's `worldgen` module and `ColumnSet::with_plaza`, and trvd's `HubModel::with_plaza`
(`crates/libretrvd/src/world/columns.rs`), whose module docs say how. Configuration: `world.map_beyond`
(`generated` by default; `captured` keeps the captured columns and the flat column past them),
`world.map_seed` (an integer, 0 by default) and `world.hub_plaza` (`captured` by default, section 1). `./libretrv
import` takes the entry and map columns of the newest capture; trvcap's `map-columns --columns-from` mends a
kit-scrubbed cut from another cut of the same world connection (the 2026-12-05 hub's: 163 columns, 2 origins, 21
plots).

## 4. Tests

Synthetic: libretrv-world's `worldgen` and `columns` tests (the plaza, determinism, the seam, the recipe, one blob in
both variants, `a_winter_plaza_grows_the_winter_rows_soil_lots_and_decorations`), trvd's `tests/map_stream.rs` and
trvcap's `columns_from_another_cut_of_the_same_world_fill_its_missing_origins_and_no_other`.

## 5. Unknowns and measurements

Results, run by hand on a hub capture (`private_plaza_measurements`, now in
`git show b002672c:crates/troved/src/world/columns.rs`; counts, heights and kinds only, OBSERVED):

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
- M13, the 2026-12-05 hub (world conn 2, client 103-475), its 903 map columns beyond the plaza against trvd's
  generated ones at the same origins, before (gen/1) and after (gen/2, seed 0; objects over seeds 0 to 2):
  - tops 5 % / 50 % / 95 %: official 78 / 83 / 90, sd 3.8; before 74 / 83 / 90, sd 4.8; after 77 / 83 / 89, sd 3.8.
    Autocorrelation at 8 / 16 / 32 / 48 blocks: 0.91 / 0.77 / 0.43 / 0.10; before 0.97 / 0.89 / 0.67 / 0.43; after
    0.95 / 0.81 / 0.45 / 0.18. Level neighbours: 71 %, before 65 %, after 64 %.
  - Layers: snow at the top 97.9 %, before 100 %, after 98.3 %; at depth 7 permafrost 48 % and stone 49 %, before
    stone 100 %, after 50 / 50. Not modelled: 6.3 % caves, the stone variant 0 strata (7 to 14 % from depth 7).
  - Lots: 73; before 1 (the generic flat column's); after 75, their top less the ground around's median 0 at 34,
    -1 at 23, -2 at 13 (official 33, 22, 9).
  - Decorations (objects of 20 cells or more): 614, 26.6 per 10,000 block columns, 175,438 cells over the ground;
    before none; after 597 to 613, 180,000 to 205,000 cells; spike 01 / 02 / 03 / plume: 269 / 131 / 154 / 29,
    after (seed 0) 240 / 106 / 153 / 29. Nearest neighbour 5 % / 50 %: 6.7 and 12.0 blocks, after 6.1 and 11.2.
  - Tint: both fields 0.14 to 0.86 (5 % to 95 %), sd 0.21, correlation 0.86 / 0.54 / 0.25 at 4 / 8 / 12 corners;
    before sd 0.18 and 0.19, 0.92 at 12; after sd 0.20 and 0.19, 0.81 / 0.50 / 0.23.
  - Light: open air 15 and solids 0 everywhere; covered air spreads over 0 to 15 officially, 15 after (U2, M7).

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
at the wall's foot; D2, the captured surroundings stay as `map_beyond: captured`; D3, the relief of the default row
(16 blocks up and down, hills about 100 blocks apart, 48 blocks of gentle ground next to the wall), the winter row's
fitted to M13; D4, no water and the hub's own look; D5, old edits behind the plaza stay (with gen/2 they stand on new
ground, and trvd warns when a world's terrain changed under stored edits).

## 6. The adventure ground

Built for adventure worlds: `libretrv_world::adventure`,
whose `AdventureGround` makes every map column of a world of a tier, and `ColumnSet::adventure`, which puts it
behind a `ColumnTerrain` as the hub's generated ground is (section 3). The ground is a pure function of the world's
tier, seed and recipe version and the position; its profile id is `adventure/<version> tier=... seed=... recipe=...`
with digests of the decorations and of the shapes (data/shapes/ and each family's code version).

### The zone list

From recipe version 4 a world of a tier is the official world's of its tier (`libretrv_world::worlds::official`,
data/adventure_worlds.yaml, OBSERVED from the aw capture of zone levels 0 to 10 and 13 and the October goldens): the
grid (hex 115, jitter 0.85, noise 300, ring zones drawn), the Sea of Regret's ring at 30 (land ~5,900 blocks from the
origin) and the tier's zone list, 26 zones at Novice to 74 from Uber 5, each zone's every `WORLD_DATA` field from its
template (key, path, look, dungeon list, loot tables, tags, layers). The skeleton is the same in every tier: the Lost
Isles weighted from ring 10, eight fixed starting zones of the tier's featured biome on rings 4 and 8, that biome's
ring zone at 8 and its sub-zones from rings 7 and 9, a mixed centre and an outer mix (each tier's rows in the data).
Uber 9 is the hub-world golden's mixed eight; Uber 8, Uber 11 and Long Shade, not captured, take Uber 10's list
(INFERRED). Players arrive at the centre of a starting hex of ring 8 drawn by the seed (OBSERVED the ring; the draw
ours). The lists are the base, every event off; a live event (`world.live_events`, `turkeytopia`, `shadowseve`,
`wild_mana_<biome>`, `scavenger_hunt_<biome>`) swaps its layers into the zones it changes, as the November and October
captures show them. A zone's ground is its biome's shape family's (below); the Lost Isles (`pirate`), the Forbidden
Spires (`spires`) and Neon City (`neoncity`, Luminopolis too) have biomes of their own. Versions 1 to 3, trvd's own (a
sea ring at 9 around seven peaceful hexes at the origin and one zone per biome), still make the worlds stored with them.

### What decides a block column

The zone the client's own layout gives the column's centre (`libretrv_world::zones`, the port of
[research/w2-zone-layout-and-map.md](research/w2-zone-layout-and-map.md) sections 3 and 4) gives its biome, and
the biome its ground. The map draws the same zones (w2 section 5), so the ground under every cell of the map is
that cell's zone's: parity by construction. The client's borders are not the straight Voronoi edges: it cuts each
cell's edges into points at most 20 blocks apart and moves each by a seed-free simplex warp of up to 10 blocks in x
and in z (FACT, `FUN_140952c40`, ported bit for bit; `ZoneLayout::warped_cell_at`), so every border is a wavy line
with features of about 70 blocks. A column takes the cell whose warped outline holds it. OBSERVED, the Radiant
Ruins capture: of the columns the straight border gives the islands but the warped one the big island, 94.9 % are
land, the big island's share; of those it gives the other way, 30.7 %, the islands'.

Each zone's ground is a **shape** (`adventure::shapes`): one module and one data file per family
(data/shapes/<family>.yaml), the row of the zone's official biome path, else its family's row. The shapes are fitted to
the official ground's statistics per path (the aw capture of 2026-11-26), not copies of the official node trees, which
are the server's. The sea and the Radiant Ruins' land (recipes 1 and 2 only) have no family: they keep the legacy
ground of their data/biomes.yaml `ground` row, rolling value noise plus hills (`adventure::Hills`), with tunnels
(section 8) in the Radiant Ruins. data/biomes.yaml gives every biome its cells, the install's natural blocks (FACT,
section 2), which the shapes take.

A block column, in order:
1. **Blend.** Each zone's field reaches into its neighbours as far as the column's own row allows (`blend`, 24
   blocks by default, 14 to 32 by row; a sea's 24). The column's own zone weighs 1 and another
   `exp(-5 d / R)`, `d` its distance along the warped outline, so a border's profile is a logistic about the outline,
   steepest on it, as the official coasts are (OBSERVED: the Lost Isles' side falls 62, 59, 55, 49, 45, 42 at 1, 2, 4,
   8, 12, 16 blocks). Every weight runs on across columns, where three zones meet too.
2. **Plateau.** Within 12 blocks of the spawn the ground is flat at the spawn zone's base, ramping to the blend over
   24 more.
3. **Settle.** The column's own zone's shape gives its height and its own liquid: carves to the sky (dells, gorges,
   sinkholes, rivers), mesas, hex offsets, lake tops. Every change fades to nothing at the warped outline and the
   plateau. Heights stay within 8 and 240. What planners read (dungeons, lots, shrines) is this natural column, never
   the cells, so planning cannot recurse.
4. **Floors.** Dungeons, lots and shrines flatten the ground under them (sections 9 and 10); on a two-level ground a
   floor on the upper level flattens that level.
5. **Cells.** The shape composes the column, from the top: its surface (or a top cell of its own: plasma, mesa rock),
   its soil to the soil tree's depth (the exe's sampler, OBSERVED exact on 20 of the 25 paths, an offset on the
   spires'), its stone, a run of stone 3:0 under the soil along hex borders where its family's measured rate says
   (`wedge`), the candy strata by height. Bands under the surface are air voids (lenses, halls, caverns) or liquid
   (the fae03 caverns' water); runs over it are a second level (the Uplands' plates and ramp treads, the Primal
   Preserve's canopy) or solid features (dragon pillars and cover, candy frosting). Water (kind 19) fills ground
   under y 60 where a flooding zone's field reaches (the sea, the Lost Isles), and a shape's own liquid stands at its
   level: water, lava 67, plasma 70, chocolate 80. Liquids are no block to players and mobs. Lava and plasma spill
   from their still cells through the world's liquid flow when a column first goes out.
6. **The floor and the air.** Bedrock (kind 15) at y 0 and 1, at y 2 in half the columns by a hash, then one cell of
   kind 35, then stone. The sea's top water cell holds value 0 and light 11, each below value 16 (the install's
   `deepwater`) and 4 less light. Air above is `AIR_CELL`, light 15.

A cell read alone equals the column's at every height, memos or not; tests/fixtures/ground_pins.txt pins three worlds'
reads and columns (rewritten with `TRV_REPIN=1` after a change meant to change the ground).

The shapes, by path (OBSERVED: what the official ground is):

| Path | Shape | The official ground |
|---|---|---|
| giantlands_01 | `giantlands` | a rolling floor at 50 to 75 under a slab of domed plates near 124-134 that never touches it; a helical stone ramp in most 128-block cells |
| highlands02 | `rolling_band` | smooth rolling ground (median 108), a cave band from y 72 under it |
| highlands_oxbow | `hexfjord` | a plain at 110-112, flat-topped hex columns over it, rivers with water at 106 |
| peacefulhills_falltrees(_caves) | `simplex_lens`, `simplex` | one simplex mapped to 75-90, a lens of air from 58 up under it, dells |
| highlands_undead | `vale` | a plain at 82-95, plateaus 108-117, a lens from 56-60, sinkholes |
| faewilds01-03 | `fae` | one surface for all three (76-116, a shelf at 96); 01 a hall, 02 a flooded hall and gorges, 03 caverns with water at 51 |
| frontier01 | `mesa_plain` | a plain at 73-86, flat-topped rock mesas, bowls, a rock stratum, caves |
| frontier02 | `ridge_plateau` | a plateau at 87-96, straight-flanked ridges to 150, a cave layer |
| tundra01-03 | `clamped_fbm` | noise clamped to each path's band, one cave lens at a fixed height |
| candy01-03 | `steppes`, `canyon`, `craters` | coloured strata by height; terraces, tilted mesas, plateaus and chocolate lakes at 100 |
| dragon01-03 | `ember`, `teeth`, `volcanic` | a plain at 69 with lava channels and a pillar lattice; facets, cover and springs; a crust over a cavern floor at 50 |
| dinosaur_swamp_01, dinosaur_forest_01 | `dino` | one stepped level field (bases 60 and 65), the swamp's water at 60, the forest's canopy 31-40 over its floor |
| pirate01 | `isles` | two sea floors (19 and 42-45) and elliptical islands with tops at 60-64 |
| spires01, spires02 | `levels` | flat levels flush with water at 60, terraces, walls up to uplands of cone domes |
| neoncity01 | `neon` | plots at ten levels on a 40-block lattice, raised squares, plasma channels flush with the top |

Each family's acceptance file (crates/libretrv-world/tests/fixtures/biome_acceptance/<family>.yaml) holds its paths'
OBSERVED statistics, statistics only. The harness (`adventure::shapes::harness`) samples trvd's ground as the official
columns were sampled: its per-column rules run in every `cargo test`, its distributions with
`TRV_BIOME_FULL=1 cargo test -p libretrv-world --lib shapes::`.

### What the official worlds hold

OBSERVED with the env-gated `crates/libretrv-tools/tests/private_ground.rs` (`TRV_PRIVATE_GOLDEN`), run by hand
on S1, c1 and the capture of 2026-10-26, counts and heights only. Per biome, the zones of one biome
path together; the surface is a column's highest cell of a ground kind or water:

- Surfaces: the highlands of three worlds lie at a median of 99 to 108 (tenth percentile 92 or 93, ninetieth 115 to
  133), the peaceful hills at 83 or 84, the frontier at 78 to 93, the tundra at 104 (snow on 93 % of it), the
  candy biomes at 102 to 104, the two-level biome at 128 to 131 and 63 to 69. One candy biome lies on nothing at
  27 % of its columns: they show the bedrock.
- Under the surface: the first stone lies a median 7 or 8 blocks down in every land biome (tenth percentile 4
  or 5, ninetieth 10 or 11). The candy biomes' underground is coloured blocks (kind 21) to the bedrock.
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

The official generator's node trees and seeds are the server's: the shapes match the official ground's distributions
and its look in plan, not its features one for one. Trees and decorations are section 7's, caves and ore section 8's.
The client's alternate biomes (zone f20) stay unused in the land worlds, as in the official ones. The flood worlds use
them: a Drowned World zone's odd-odd hexes take its f20 ground (data/adventure2/drowned.yaml `sub_biomes`).

The Drowned World (`world.drowned`, on by default) stands on the Flood family (`adventure::shapes::flood`): one
shape a ground, its sea at y 100 (the family's `shared.sea_level`), and a linear blend between grounds (half width
11, `shared.blend`) where the land worlds blend exponentially. Its Larges, lairs, outposts, start ship, dragon lairs,
trader ships and props stand by its file's `placement` rules (`adventure::dungeons_gem`): a Large's or a lair's plug
the median top around it + 1, the sea counted at 100 (a Large's within 101 to 105), a dragon lair's the seabed's + 1.

The Cursed Skylands (`world.skylands`, on by default) float over the void on grounds of their own
(`adventure::sky::land`, data/adventure2/skylands.yaml `ground`): slabs on the starts and the odd-odd hexes of zones 6
to 10 (the highland and the undead big island) and on zone 11's two hexes (the radiant home), and per zone the High
Lands' noise islands, the lakes' low ground under pond plates, the Fractured Land's holed sheet, the Cursed Islands'
discs and sheets, and the radiant islands. A block column passes the stages of `adventure::sky::islands` in turn: its
ground and ore, plants and decorations, lot, start pad and kits, water, layer services and shafts, its air currents
lifted after each. A Large stands on each odd-odd hex's square centre, its plug on the natural top (82 to 95); lairs come
from their layer's pool, on land but zone 12's, which may stand in the air. `sky_parity` (`libretrv_world::adventure`,
by hand with the install, the dungeons and the archive) prints each research note's acceptance row beside trvd's on the
capture's seed.

### The open ground's mobs

`libretrv_world::spawner`, data/spawn_layers.yaml, tuning.yaml `spawner`. An official zone's mobs come from the spawn
layers its template lists (WORLD_DATA f9), not from its biome family: each layer row holds a density of points per
16 × 16 column and its prefabs' weights (OBSERVED, the aw capture's spawn points plus births, levels 0 to 13), where
they stand (the ground's top; `sea_floor` for the Lost Isles' layer; a y band for the dino forest's canopy layer and
the giantlands' two levels) and nothing else. On a column of two levels (a slab or a canopy over the floor, a cavern
floor its shape names under a crust) a point stands on the level its band holds, and a point of no band (the
invasion's, a biome rule's) on either, by a draw of the column; a pack stands on its point's level. A column is laid once, from the seed, when it enters a player's stream
circle: single mobs, 6 or more blocks apart, none within 32 of the spawn or its mob's search. A point wakes with a
living player within 64 blocks in 3D (the nearest first, up to 24 a player and 128 a world, ours) and carries its
zone's tags; a killed one stays dead until the world is reset. From Elite, 1.7 % (3.5 % from Uber) of the layer
births are world bosses and from Uber 3.2 % quest elites, by data; a `worldboss` prefab (dragoni, giant terracotta,
t-rex) is always one; both are affixed from Elite (×1.5 again, tag `affixes`, no affix effects yet). The shadow
invasion lays packs of 1 to 5 shadow fae and lone shadow knights (the `elite` role) from Elite. Event layers come in
through `world.live_events` (Turkeytopia OBSERVED; the Shadows' Eve layers take the base rosters, INFERRED).

Measured against the table on four seeds (levels 2, 4, 7 and 10, every third column of ±2,880 blocks): fae 0.11 to
0.13 points a column (0.134), candy 0.22 to 0.26 (0.27), dino forest 0.41 to 0.47 (0.49, the upper layer at y about
104), the isles 0.071 to 0.077 (0.082) on the sea floor at y 18 to 35, peaceful 0.02 to 0.04 (0.026). The giantlands
(levels 10 and 13, 4 seeds, 3,200 map columns) hold 0.21 on the floor and 0.18 on the plates (0.224 and 0.196),
0.39 a column in all. Not made: the Good Karma NPCs' layers, the Lost Isles'
`oceanspawns_lesser` sharks (never born in view), the Uber-12 `levelbanded` layers and the invasion's three tags
(masked in the capture).

### The spawn shrines

`libretrv_world::adventure::shrines`, the official server's outposts. Every official adventure world's 8 starting
zones carry `startingzone` (Novice's `peaceful` too) and each names a `biome/gen/target_outpost_<word>` list
(OBSERVED, 12 of 12 aw worlds and 6 of 6 golden ones); s1 shows two whole shrines and its map two type-6 records, so
INFERRED one shrine a starting zone, the world spawn one of them. The install ships no pad (FACT): each is the dungeon archive's
`shrine/<folder>/spawn_pad_01`, read in place from `world.dungeon_archive` as a one-piece kit.

- **The pad** (FACT, the archive): 41 × 44 × 41, its plug at local (0, 5, 0); stone steps from y 0 to 7 rising three
  cells over its ground, about 31 blocks across at the bottom and 27 at the walking floor (the top of y 7); carves
  around them from y 5 to 8 and over the box at y 43; two radiant torches; the beam
  (`placeable/deco/tutorial_tower_beam`, kind 59) at y 32 over the plug; three updraft sources. Its objects: the
  biome's adventure giver, the Outpost Merchant, the catastrophe pentapod, the biome's workbench, the Loot
  Collector, the armor forge, the Rejuvenation Station, the Rally Blade, the personal chest, the how-to sign and a
  sign record; the Highlands pad adds the tutorial Qubesly and the donation bench. The pads differ by an anchor or
  two (the peaceful one has no giver and no workbench, the Sundered Uplands' a buff merchant in the giver's place).
- **Which pad** (data/kits.yaml `spawn_shrines`): a starting zone's outpost word's: highlands at Novice, tundra,
  death (the Cursed Vale's), frontier, fae, candy, neoncity, dino, dragon, spires, giantlands from Uber 7, Uber 9's
  eight one each (OBSERVED); a starting zone of trvd's own recipes takes its tier's, an outpost without a pad the
  fallback's, the Highlands'. Each has its adventure giver.
- **Where it stands**: the spawn's shrine (in the arrival's hex) with its plug on the spawn's column, its floor the plateau, turned
  so that its plug faces `turns` (2): the Highlands pads, plug facing 0, turned 180° (OBSERVED, the fitted shrines of six
  worlds), the tutorial's village, plug facing 2, unturned (OBSERVED; INFERRED the rule); each other starting hex's on its site, else its centre, turned by a
  draw (ours; OBSERVED, another world's second shrine turned a quarter), its floor the median ground around it and
  its ramp as a land dungeon's (section 9), inside its hex's cell with the clear margin. As every kit, its plug
  stands one cell over its floor.
- **Its ground and cells**: flat at its floor under its footprint, easing back around it; no plant, decoration, cave
  mouth, surface ore, lot or wild mob beside it. Its cells take the place of the ground, colours as structure, every
  block protected and with the no-item bit but the ore (kind 27), which breaks and gives its ore (OBSERVED, the
  tutorial's mining pits: within 8 blocks of the 35 signs and carts 124 ore cells carry neither bit and 4,464 rock
  cells both; no ore cell of aw's carries either); an upward updraft source lifts its air current as in the Sky Realm
  (section 11). The world map lists it as an
  outpost (type 6) at its beam (ours). The profile id names the shrines (`shrines=<digest>`); version 17 brought
  them, so a stored world of version 16 is made anew.
- **The arrival**: the spawn's column tops out at the beam, which stops no player, so a player arrives on it and
  falls about 24 blocks onto the floor. OBSERVED: s1's first move stood at the shrine's centre about a block under
  its beam, falling; INFERRED that the official arrival began on the beam. The respawn and the void's rescue go to
  the same spawn.
- **Its objects** stand as the world's (form A), turned with the pad, each NPC creature running its brain as the
  official server bore them (docs/flows.md, Spawn shrines). Each stands where the official server's do: a station or
  a sign in its anchor's cell; an NPC born there, or in the cell over a kind-76 anchor, risen out of the blocks it is
  born in, else dropped onto the first under it short of another object's cell (OBSERVED: the tutorial village's and
  the Highlands outposts' objects at their anchors' heights, the Qubesly over their anchors on the floor, the mining
  signs on their rocks). The sign record and event NPCs are left out. trvd serves the giver, born with its offer in its 0x336 s1.0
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
section 1). An updraft source (158: the Radiant Ruins', the dino air trees', the giantlands top devices') keeps its
colour, which is its strength, its flags and bits 29 and 30, and lifts air currents over it through whatever runs
there (a canopy); still water (19) keeps its turn, both turned with their decoration (section 11). The dragon
pools' lava (67) is kept as it is.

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
- The wg2 capture stores (OBSERVED, objects matched to their blueprints per path, which set the growth rows): the
  cells under the origin stand in the ground, written over it, the ground kept where the blueprint holds no cell;
  the spires stand 3 blocks lower than the trees around them; the Prehistoric Forest grows on its floor, on its
  canopy and (stalactites) under it, and a tree on its floor leaves no canopy in a column where its cells span the
  canopy's (1.5 % of such columns hold some), so the air trees stand in holes of their footprint's size; the
  giantlands rocks on its floor and trees and updraft devices on its plates (their blueprints in
  `blueprints/2022/giantlands/environment/`). A growth denser than one a grid square draws as many candidates a
  square as its mean, rounded up, those of a square at least 5 blocks apart (ours).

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

### Harvest layers

Code: `libretrv_world::adventure::harvest`, data `data/harvest.yaml`; the spaced sampler it shares with the ore,
`adventure::spaced`. Resource plants (kind 63), wild plants (kind 64) and harvesting entities come from the
harvest layers an official zone lists (WORLD_DATA f9), one pass a layer, by the layers' official names.

- **Measured** (OBSERVED, the adventure worlds' capture, natural plants only; research aw/plants): rates per
  10,000 land columns of the biome path do not depend on the zone level; within a layer no two plants stand
  closer than 6 blocks, plants of two layers overlap; cave plants (`caves01_harvesting`) are not spaced, 1.2 to 2.3
  per 1,000 covered floors. The Primal Preserve's plants all stand on its canopy. On a ground of two levels a top
  plant stands on the floor or the upper level, the one its `heights` hold, by a draw where both do (the Uplands'
  ferns on both, its powercells on the plates). Wild Trovian Mana is
  `mana_active`, a live event's swap of a biome's `mana_*_inactive` layer (data/adventure_worlds.yaml
  `wild_mana_*`, config `world.live_events`): the rotation is the config's. The Lost Isles' buoys
  (`harvesting/buoy_*`) are entities at the sea's top, 0.46 per 10,000 water columns.
- **Cells**: a resource plant's value 0 and a drawn quarter turn, light 15 (0 in a cave), its block entity
  `08 <len> <path> 10 00 1E`; a wild plant's state 2 (ready, bits 16 to 19) and its value (mana 20), its block
  entity the garden form `{interactive, entity, plant} {0, 2, 0, tag, 0, 0.0}`. A decoration, surface ore or a
  dungeon takes a plant's place; a harvest plant takes a small plant's.
- **Objects**: a wild plant's interactive and a buoy are shown as placed objects when their column streams in,
  their entity id the cell's own (`harvest::wild_entity`, from 2^40), so the world keeps no table of them. The
  official server sends them as kind-78 chunk records, whose body trvd does not build.
- **Props** (`world.props`, absent none): the peaceful hills' giant sunflowers (77 % of their Sunlight Bulbs, no
  install blueprint) are cut from captures by `trvcap props` into a private folder (blueprints and `props.jsonl`,
  never in a git work tree) and stand 0.58 per 10,000 peaceful columns on the spaced sampler, as decorations whose
  bulbs carry their bodies.
- **Ours**: the canopy rule for a zone whose ground has a canopy; groups of the loose sunlight bulbs; the cave
  rate's floors cap (4 a column); which giantlands layer holds its plants and which isles layer its buoys
  (INFERRED); no winter flowers, flower beds, lily pads or Long Shade plants (`harvesting_uber12_*` empty below
  zone level 15, INFERRED).

s9 section 5 had left the tail's form UNKNOWN because it read the columns two bytes off
(research/protocol-map/world.md section 2.2, fixed since). The old goldens' columns that the earlier redaction
kept are whole: their model cells carry their block entities as the new capture's do.

## 8. Caves and ore

Code: `libretrv_world::adventure::underground` (caves), `libretrv_world::adventure::ore` (one ore generator for
every zone and the Sky Realm), data/ore_layers.yaml (the ore layers), and the ore's drop in
`libretrv_world::drops` with data/loot.yaml `blocks`. Under an adventure world's surface run caves; the resource
block lies in mounds on the ground and on the caves' floors, by the ore layers each zone lists.

In a release build a column takes about 0.8 ms to make and encode and 0.4 ms to deflate at level 6 (0.7 ms at 9,
`world.column_deflate_level`), 1.46 KB on the wire at 6 and 1.36 KB at 9 (2026-11-28, one column of each of 13
biomes, real decorations; the official server's were about 4.7 KB). The ground keeps what reads cost most: each
decoration grid square's decoration, each block column's blend (zone, height, water) by map column, and the
profiles of the block columns read alone, so a body's single-cell reads and the columns made share them; each is
bounded (at most about 4 MiB a world together) and never changes what the ground gives
(`the_ground_gives_what_it_gave_before_its_memos`). The ground pool makes a world's entry columns at once on all
its threads and the world's, then the streams' columns, the worlds in turn and each player's nearest first,
dropping those no stream asked for in 2 s, at a lower priority than the world threads
(`libretrv_world::ground_pool`).

### What the official worlds hold

FACT: kind 27 is the resource block (`$Block_Resource_name`, research/w3-world-data-and-content.md section 4), and
the client registers the models of its ores by the cell's value (`FUN_140454310`, through `FUN_140453990`): 0
common, 1 uncommon, 2 rare, 3 fire, 4 star (the golden soul's), 5 recipe, 6 ice, 7 the somber soul
(`ore_darksoul_face`), 8 sky, 9 cinnabar, 10 cryptic, 11 to 22 the later ores, 23 to 25 the builder's box, chest
and vault, 26 nitroglitterine, 27 veridium, 28 the bard's, 29 and 30 the two-level biome's upper and lower ores
(Irradium, Emberslag), 31 to 33 `maxuber1` to `3`. The install's texts name where each lies and nothing by tier:
Shapestone "in most biomes", Primordial Flame "within Shapestone, Formicite, and Infinium veins", Glacial Shard
"only within Permafrost zones", Cinnabar "native to the Forbidden Spires", the Somber Soul "in the Cursed Vale",
the Golden Soul "rarely when mining ores across Trove"; the Ice Dragon Egg Fragment comes "rarely when MINING
Glacial Shards", and `item/lootbox/mining` is the Miner's Trove. Long Shade (15) has ores of its own
(`ore_lichen`, `ore_rune`, `ore_deep`).

OBSERVED in the adventure worlds' capture (client 103-473, zone levels 0 to 10 and 13, one player; counts only,
read in place):

- **Layers**: each zone's ore comes from the `biome/gen/ore_*` layers its template lists (WORLD_DATA f9,
  data/adventure_worlds.yaml): `ore_commononly` in the Novice zones, `ore_standard` (or `_reduced` in the Firefly
  Party and the Alkali Flats), `ore_dark` in the undead zones, `ore_ice` in the tundra, `ore_fire` in the
  Dragonfire Peaks, `ore_fire_cryptic` in Neon City, `ore_spires`, `ore_giantlands`, and the Primal Preserve its
  own layers. Peaceful (but its Novice outpost), the Lost Isles, the sea and the dino swamp's and the giantlands'
  starting zones hold none. The `ore_uber12_*_levelbanded` layers add nothing at levels 0 to 13. No layer changes
  with the tier from Adept on.
- **Nodes** (26-connected parts of ore cells) hold one value each, a mound of 3 layers (57 %) or 4 (42 %), about
  8, 7 and 5 cells a layer from the bottom, a footprint of a median 13 columns, sunk a block or two into the ground
  or into a cave's floor (cells against the column's top: -2 8 %, -1 23 %, +1 38 %, +2 16 %, +3 7 %), with a hard
  cap: 20 for common, uncommon and rare from Adept, 15 for Novice common and cinnabar, 12 for Irradium, 5 for the
  small fire, ice and Emberslag nodes, which stand apart. A third to a half of the big nodes reach the cap.
- **Mix-ins**: one golden soul cell in about 10 % of the big nodes from Adept (1 to 2 % in the dark layer, none at
  Novice); in the dark layer the somber soul (1 to 3 cells) in about 30 % and a fire cell in about 24 %; the
  giantlands' lower nodes the somber soul in 13 %. The recipe ore (value 5, about 1 % of the nodes) has no item.
- **Rates** per 1,000 land columns, on the ground and in caves: commononly 0.84 and 0.96; standard 0.34 and
  0.53, fire 0.085 and 0.111; reduced 0.43 and 0.24; ice 0.19 and 0.21, ice ore 0.29 and 0.28; dark 0.44 and
  0.44; fire 0.28 and 0.46, fire ore 0.24 and 0.44; cryptic 0.17, fire 0.21, no cave node; spires 0.135 common and
  0.150 cinnabar, no cave node; giantlands Irradium 0.34 on the upper level, 0.12 of the others and 1.22
  Emberslag on the lower level (most under the overhang); Primal Preserve 0.65 and fire 0.145.
- **Caves**: covered air (air under the column's highest ground cell) holds 0.2 to 4.9 % of a path's ground
  (dragon03's caverns 22 %, the giantlands' overhang 40 %), 2.5 to 22 caves (6-connected, 8 cells or more) per
  10,000 block columns.
- **Mining**: every ore cell broken gave one cube of its model's item, value 4 `crafting/goldensoul` and 7
  `crafting/darksoul`; 9 ice cells gave 20 Glacial Shards and 2 Ice Dragon Egg Fragments; 2 Miner's Troves fell in
  502 ore cells; no bismuth or lava fragment in 32 rare and 7 fire cells. Ore health does not scale with the tier.

### The ore generator

One generator makes every node, in the land worlds and in the Sky Realm. data/ore_layers.yaml holds a row per
official ore layer, each a list of node kinds: a shape (cap, or a geometric draw of a mean up to it; budget, band,
start, walk, spacing), a place, a rate, the values by weight, the ground heights its seeds take, and the mix-ins.
A zone's layers are its official template's that have a row (a zone of trvd's own recipes takes its biome's
`ore` in data/biomes.yaml), so peaceful and the isles hold none.

- **Growth**: from its seed, walks of `walk` steps start at a layer drawn from `start`. Each step stamps its cell
  and one horizontal neighbour, then moves to one of its 18 face-or-edge neighbours inside the band. The node
  stops at its cap or after `budget` stamps per cell of the cap.
- **Placement**: per 64-block square, candidate seeds at random block columns, their count solved so that `rate`
  nodes per 1,000 eligible columns stay once a candidate within the kind's spacing of one of higher priority is
  dropped. A layer's candidates are the same in every zone that lists it. A surface seed stands on a land top (off
  the shore, a cave's mouth, the spawn's plateau, a lot and a dungeon's ground, within the kind's heights: the
  giantlands' upper level from 100, its floor under it; where a column's two levels both suit, one by the seed's
  draw); a floor seed on one of the column's covered floors.
- **Cells**: a node's cells under its seed's layer replace the ground; above the ground (or a floor) they fill air
  only standing on the ground or on more of the node; grass under a surface node's ore shows its soil (OBSERVED:
  dirt under 76 % of the official nodes' lowest cells). Each node takes one value by weight, then each mix-in by
  its chance: a chain of neighbours from a cell of the node.
- **Node size option**: `ore.node_scale` in data/tuning.yaml (1), or a world's `world.ore_node_scale`, 0.25 to 8.
  At a scale `s` a cap and a mean are `s` times as large; the walks, the band and the spacing grow by the cube root
  of `s`. A scale other than 1 is in the ground's profile id (` ore=2`).
- **Caves**: each shape's voids are its own bands (section 6), fitted to its path's official voids. The tunnels
  (`underground`, data/biomes.yaml `caves` their radius) run only in the zones on the legacy ground, the Radiant
  Ruins' land of recipes 1 and 2.

Measured with a scratch probe over ten worlds (levels 0 to 13, 128 × 128 patches every 512 blocks, 2 to 11 M land
columns a layer), as the capture was measured; nodes per 1,000 land columns on the ground and in caves:

| Layer | trvd | Official |
|---|---|---|
| commononly | 0.86, 0.91 | 0.84, 0.96 |
| standard; fire | 0.34, 0.52; 0.09, 0.11 | 0.34, 0.53; 0.085, 0.111 |
| reduced; fire | 0.43, 0.24; 0.01, 0.06 | 0.43, 0.24; 0.01, 0.057 |
| ice; ice ore | 0.19, 0.22; 0.29, 0.28 | 0.19, 0.21; 0.29, 0.28 |
| dark | 0.44, 0.44 | 0.44, 0.44 |
| fire; fire ore | 0.28, 0.47; 0.24, 0.44 | 0.28, 0.46; 0.24, 0.44 |
| cryptic; fire | 0.17; 0.20 | 0.17; 0.21 |
| spires; cinnabar | 0.134; 0.148 | 0.135; 0.150 |
| giantlands 29; 0-2; 30 | 0.34; 0.12; 1.25 | 0.34; 0.12; 1.22 |
| Primal Preserve; fire | 0.63; 0.15 | 0.65; 0.145 |

Full big nodes on the ground: 3 layers 57 %, 4 layers 40 %, a footprint of 11, 13 and 15 columns, cells against the
column's top -2 11 %, -1 20 %, +1 39 %, +2 20 %, +3 7 %; 31 to 43 % at the cap (official 24 to 55 %). Golden
soul in 6 to 15 % of the big nodes (dark 0 to 4 %), the somber soul in 26 to 33 % and fire in 18 to 24 % of the
dark ones. Ore cells per land column run 0.8 to 1.7 times the official by path, mostly above it: trvd's nodes are
fuller, the official ones hold more broken pieces of a cell or two.
`private_underground_of_the_official_worlds` prints the official nodes by path, main value and place for the next
capture.

### What stays ours

Every cave's shape: the shapes' bands match each path's voids in their statistics, not the official caves one for
one. Not made: the recipe ore, the somber and cinnabar nodes lying past their own biomes (about 0.3 % of the nodes),
the Long Shade ores (no capture), and the Iridescent and Wrathflame egg fragments from mining (no rate seen).

## 9. Dungeons

An adventure world's dungeons are kits of pieces assembled by the client's generator's rules
([research/w11-dungeons.md](research/w11-dungeons.md), `libretrv_world::dungeons`) and placed by trvd's own rules
(`libretrv_world::adventure::dungeons`, all ours):

- Each hex of the layout whose zone is a biome's, not a starting zone's (OBSERVED: the official starting hexes hold
  lairs too, 14 in the 12 aw arrival hexes; ours to keep them clear), holds dungeons by its biome's row
  (data/biomes.yaml `dungeons`): from the row's first tier on, a large dungeon at the row's chance, then 0 to 5 lair
  sites by the row's weights, each a recipe lair at the row's share (two a hex at most, while a recipe design is
  left) or else a lair. The row's `density` multiplies all of it (ours, the owner's: about 2.5 times the dungeons,
  50 blocks apart): the hex draws its sites that many times by the weights, the last draw at the factor's fraction,
  and its large dungeon's chance and its most recipe lairs are that many times the row's. Each biome's density is
  tuned so that its count over the dungeon sweep's 16 tier worlds is about 2.5 times the count at factor 1 with
  the 6-block gap before; Candy (2.1), Frontier (1.75) and the Lost Isles (1.5) reach less at the cap of 10, the
  gap leaving no room (in the Isles, for more large dungeons on the sea's squares), and the Sky Realm keeps the
  official count (1). A value is the biome's own where its captures reach the line, else the top row's (a large
  dungeon at 0.18, OBSERVED: 50 of the aw capture's 274 well-covered biome hexes hold one, a lower bound; today's
  one site at 0.5 and recipe lairs drawn among the lairs): Frontier, Candy and Dragon (but its empty share) have their own,
  from the Shadows Eve weeks, Highlands its lairs, mostly from Novice, and its recipe share, from those weeks,
  the Lost Isles theirs, Peaceful the isles' (a stand-in), Tundra its recipe share, and Novice Highlands has no large dungeon. The kit is
  one of its biome's: those of the folder `world.dungeons` names, each in its official land by its exact name
  (data/kits.yaml `kit_biomes`: WIKI, trovesaurus's page of it, or OBSERVED) or else the biome its name's words say, and of the
  dungeon archive, or trvd's own lairs from the install's blueprints without either, and the captured lairs of
  `world.lairs`, each in the biome its name's first word says (outposts in none), held by its own box. A hex draws its
  designs without repeats, a design first, then one of its variations. Each is assembled with a seed of the hex (up
  to three tries): the large dungeon in the hex's square, the world-aligned square of 128 blocks (128 i to 128 i +
  127) whose middle lies in the hex's cell nearest its site, within 128 blocks of it, its root's plug over the
  middle and the first of its layouts that stays inside the square (FACT: the client's dungeon box is 128 × 256 ×
  128 with the plug at (64, 100, 64); OBSERVED, the aw capture: 36 of 36 matched kits' root plugs at (64, 64) mod 128,
  each of 43 quest boxes inside one square, 42 of them in the square this rule picks, 36 of them reaching past
  their hex's cell and 22 past their zone); a lair at the first of up to 64 points drawn evenly in the hexagon about
  the site where its footprint stays 50 blocks clear of the hex's other dungeons and of every large dungeon near,
  its boss spot 92 blocks or more from those large dungeons' plugs, and the natural ground under it and around it
  rises and falls by 16 blocks at most (tuning.yaml `dungeons`). Each one's root's plug lies one cell above the median natural ground
  around its footprint, read 2 and 4 blocks out (OBSERVED: within 1 block for 22 of 34 matched official records).
- In a zone of two levels (the Sundered Uplands, map flag f29), half the lair sites stand on the upper level, the
  plates, and half on the floor (INFERRED from its two lair layers, `lair_giantlands_topside` and `_underside`;
  OBSERVED 8 of its 17 lairs and recipe lairs over y 100, the rest under). An upper one needs a plate under 3 in 4 of
  the points around it and stands at their median top; the plate is levelled to its floor over its footprint and
  eased back over its ramp, and the floor under it stays. A shrine or a large dungeon stands on the plates where
  that holds (OBSERVED 3 of 4 outposts). The map record of a dungeon on the upper level sets f6, the client's
  upper-level marker (FACT, `FUN_14052cf50`; OBSERVED, all 11 records over y 100 set it, none under). A five-star
  kit's record (one holding tag 77, placed by name) has type 7, `Dungeon_Master`, the compass's MegaDungeon icons
  (FACT, the exe's enum and compass.swf `MEGA = 7`).
- The Uplands' shroom outposts (biomes.yaml `dungeons.outposts`; FACT, the archive's lone blueprints
  `shrine/giantlands/e_giantlands_outpost_shroom_{topside,underside}`) stand in each Uplands hex first, the topside
  one on the plates 0.25 times a hex and the underside one on the floor 0.54 times (OBSERVED aw, 28 whole hexes: 7
  and 15 records), at lair points by the lair rules, with no mob; their merchants and stations stand as a mob-less
  dungeon's. Their type-6 records stand at their blueprints' origins (OBSERVED, 42 of 42).
- With `world.dungeon_archive`, the dungeon archive's `lair` and `shrine` kits load too, each named by its path
  (`lair/candy/cookie`), in its land folder's biome, with its path's class (data/kits.yaml). A kit stays out of every
  draw, placeable by name only, without a biome or boss spot, with the five-star tag 77, as an archive kit with a
  piece that did not load, as one no layout can be assembled from (none of its roots fits its bounds with a plug
  answering each socket: the archive's `lair/ncn/conquest/bsodtower`; data/kits.yaml `pieces_added` gives `darktemple`
  the one piece answering its root's socket 16, which its manifest leaves out), as a copy of an earlier
  source's kit, as a room, Pinnacle or lobby of the Shadow Tower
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
- A lair stands only inside its hex's cell, 3 blocks around its pieces included; a large dungeon only in its square,
  off the spawn shrines by 3 blocks. No two dungeons on the ground stand nearer than 50 blocks (tuning.yaml
  `dungeons.gap`; ours, the owner's), counted along the straight line between their footprints' nearest cells,
  their hexes' or not: a lair keeps the gap from its hex's dungeons and from every large dungeon that stands; each
  dungeon a hex draws has a rank, a draw of its hex's, and of two large dungeons, or two lairs of two hexes, drawn
  nearer than that, the lower gives way (an admin's placed kit always stands; two large dungeons are weighed on
  where their squares' layouts stand, before their ground is read). A Sky Realm lair in the air keeps 6
  blocks from its hex's others and tries 8 points (`air_gap`, `air_tries`), as before. A site on the shore or in the sea, or whose median ground around it lies there, a dungeon whose ramp
  (below) reaches the spawn's plateau, or one past the world's height holds none. A redone ground's dry land under
  the sea's level is no shore: the Uplands' floor holds lairs there. But a large dungeon whose ring (below) lies
  under the sea at half its points or more stands on the sea: its root's plug at y 61, the sea's top plus 1, with no
  floor or ramp, the ground and the sea under it as they were but for its cells and the air between them (OBSERVED,
  the aw capture: the plugs of all 8 matched roots of the Lost Isles' large dungeons, five kits, at y 61).
- Within its pieces' footprints the ground lies flat at its floor, the cell under the root's plug: higher ground is
  cut down to it and lower ground raised, and eases back to the natural ground over 8 to 24 blocks around them: the
  ramp is half the largest step from the floor to that ground. Where two dungeons' ramps meet, the ground blends
  their slopes, each ruling its own edge, and steps more than either alone: two floors 32 apart and 6 blocks apart
  step 8 a column at most (ours; whether the official server levels the ground there is UNKNOWN). Steep ground beyond that stays steep. Within 3 blocks of the
  pieces the ground holds its own cells only: no cave or ore at any depth, no plant and no decoration (ours). The
  pieces' cells take their places over the ground in placing order, root first and each piece before its children: a
  later piece's carve cuts an earlier piece's blocks and its block fills an earlier carve, but bedrock and the
  indestructibles (15, 26, 60) stand (FACT, exe `FUN_1408b5540`; OBSERVED, the aw capture's one Lair_Spire: its boss
  room cut 3,542 of its 3,743 carves out of the spire, and 169 of the other 200 stand under the room's own later
  pillars). A carve's cell and a spot tag's are air, and, at and under the
  floor, so is every cell of a block column between its lowest and highest block or carve that no piece writes, over
  all the pieces (FACT, the client's stamper records carves but not tags; OBSERVED, 99.3 % of those cells under the
  official ground are air and none is terrain); below and above that the ground stays. A lair cut from a captured
  world gets no such fill: its air there is already its carves (ours). So the flat floor is the ground's, and the
  rooms under it are dug out by this rule; under some surface plates (sandworm, faetemple) it opens a large cavern
  walled by natural ground. A colour voxel (21, 24) becomes kind 23 (OBSERVED: 96.8 % of 678,018 type-21 and 98.7 % of
  4,075 type-24 voxels of 241 kit pieces matched at 140 places of the aw capture; the client exe maps neither, FACT) and
  the kinds every official cell marks get wire
  bit 29, as in the official dungeons, so only a blast breaks a wall and it gives nothing (the ore excepted, as in
  every structure: section 6)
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
  such a dungeon wakes 64 blocks off (tuning.yaml `dungeons.standing_reach`) and places its pieces' stations as the
  server's objects once; it is not cleared by a boss, its end coming from its quest
  (`libretrv_world::dungeon_runs::end_marks`, `Registry::end_dungeon_quest`): its quest portals (below), and the
  world's quest marker stamped on top of its pieces' box, centred, as one change kept in the world's edits. A tag 10 is
  a prism's spot (`Spot::Prism`), air like every spot.
- Its mobs (data/biomes.yaml, `libretrv_world::dungeon_runs`): a woken dungeon's boss is drawn by weight from its
  biome's `bosses` (a large dungeon's from `large_bosses`), each lesser boss spot's mini boss from `mini_bosses` and
  each enemy spot's mob from `dungeon_mobs`, a seed of the spot's cell drawing, so a dungeon woken again holds the
  same mobs. The weights are the aw capture's counts per biome family (levels 0 to 13) of the lair bosses, the large
  dungeons' bosses, the quest mini bosses and the residents on structures and in caves (OBSERVED; the giantlands'
  residents INFERRED from the mobs near its lair bosses, the isles' lair bosses from their large dungeons'; peaceful
  takes the highlands' lists, ours); the mini bosses of the biomes where none was seen are the wiki's one-star bosses
  (WIKI), or their lair bosses (ours), as a lesser boss's quest names it. The shadow invasion's knights and fae stood among them in the capture (their
  three extra tags) and are left out of the residents. The strength of each is mob_tiers.yaml's, its levels 0 to 10
  and 13 OBSERVED in the same capture.
- Its Cursed Skulls (data/biomes.yaml `dungeons.skulls`, `libretrv_world::skulls`): a lair's boss spot or a large
  dungeon's lesser spot may hold a totem in place of its boss. The same layout held skulls in one world and a boss in
  another (OBSERVED, aw and na: 19 lair layouts and 6 lesser pieces seen several times held both), so each spot
  draws once, with a seed of its cell, at its biome's share: 77 of 294 lair quests and 44 of 99 lesser ones in all,
  a biome its own where it held 10 or more (Spires 15 of 22 lairs, Giantlands 18 of 22 lesser spots); never a recipe
  lair's or a large dungeon's boss (0 of 45 each). It runs one named assault of its biome, drawn with a seed of its
  spot (data/world_quests.yaml: the official quests' fixed two waves, 3 then 4 mobs in 110 of 122); a biome with
  none holds no skulls.
- A dungeon's portals are a plan of its layout (`libretrv_world::dungeon_runs::PortalPlan`), the exe's rules (FACT,
  103-457: `FUN_1407e32a0`, `FUN_14093d310`; tags by `KBlockTag`, 7 Teleporter, 8 QuestTeleporter, 11
  QuestTeleporterOutside). Its teleporters (`portal_dungeonbasic`) stand on every tag 7, none when it has fewer than
  two, shuffled by the exe's swap rule with a seed of the dungeon (ours: its kit's name and root's plug) and linked
  in a ring, each to the next. At its quest's end (its boss's death, a Dark Heart's end) its quest portals stand:
  `portal_questcompleted` on each tag 8, then `portal_questoutside` on each tag 11, in placing order, in a ring the
  same way (a lone one to itself); a layout with neither gets none. Each stands on its cell's centre and takes a
  player within 5 blocks (FACT, its CanInteract) to the next one's place exactly (OBSERVED, 9 of 9 uses). The
  teleporters stand once a player first comes within 64 blocks, whether the dungeon wakes or the world's mobs are
  full; no portal goes when the dungeon sleeps, and none is made twice, until the world goes (OBSERVED: the same ids
  on view re-entry, cleared dungeons' portals standing); a player is shown them with their map columns, as placed
  objects are. A Shadow Tower room's quest portals stay ours: tag 8 to the
  room's exit, in a quiet part its arrival. A lair cut from a capture (`trvcap lairs`) takes its tags 8 and 11 from
  its quest's portal list (0x17E) and its tags 7 from the teleporters inside its box; with no list seen, no quest
  portal. A folder cut before this held a guessed tag 8 beside the boss and no tag 7 or 11: cut it again into a new
  folder and point `world.lairs` at it.
- Ours, on the owner's rule that every boss leaves an exit and every sealed boss room has a way in
  (`PortalPlan::of`; the exe adds neither, FACT: `FUN_14093d310` has no fallback, OBSERVED 4 of 4 quest ends with no
  tag 8 or 11 stood no portal). `libretrv_world::dungeon_reach::DungeonReach` joins the dungeon's cells into the
  parts a walk crosses through air, plants, barricades, vanishing blocks and walls the block tool breaks (hardness 300
  or less, not protected; kind 23 and hard dirt and stone stay walls); the boss's room is the part where it stands,
  sealed when that is not the open air's part. When no quest portal in the room leads to a place the open air reaches, a
  `portal_questcompleted` stands by the boss (3 blocks across from it and other portals where the room has space),
  first in the ring, unless one already stands in the room, and if that still leaves no way out, a
  `portal_questoutside` at the entrance (the standing place nearest the cell over the root's plug, a block of height
  counting as 4 across), next after the first portal in the room. A sealed room no teleporter leads into gets a
  teleporter pair, the entrance and by the boss, beside the layout's ring. A boss whose spot lies in a block with no
  open cell within 2 would be buried and keep the exe's plan; no kit's is. The ground works a dungeon's plan
  out once (`AdventureGround::dungeon_portals`; a big dungeon's takes tens of ms). `trv-dungeon-sweep` (libretrv-bench)
  spawns every overworld kit in its own trvd, kills its boss with `trvctl mob kill --bosses` and checks what a test
  client is sent.
- A Shadow Tower room keeps the same rule (ours, `libretrv_world::pads::room_portals`, worked out with its run): a walk
  from its arrival (`DungeonReach::walk_room`; the run's world is air, so the room has no ground) ends each totem it
  meets, the boss spot's once the others have, opens a gate once its part's totems have ended, crosses a totem's body
  only once its quest has ended (`TOTEM_BODY`), takes its teleporters and, after the clear, the portals of the clear.
  A spot the walk misses gets a teleporter pair from near the arrival to near the spot; a clear with no portal the walk
  reaches gets one by its chest to the exit, and one leading beside the next portal when the walk does not reach it.
  No room of the 103-475 kits needs one (2026-12-05: every kit, 64 seeds per floor). `trv-dungeon-sweep --tower`
  plays each pool kit at each difficulty as a run of its room and a floor's Pinnacle (the admin socket's
  `tower.run`): arrival, teleporters, totems, chest or vault, the clear's portals and the next portal, each
  `TeleportTo` checked against the plan.
- The world map's list (`worldmapdungeon`) holds the dungeons within 6 rings of the spawn's hex from the world's load,
  and each dungeon past them once a living player comes within 256 blocks of its record (`MAP_REACH`, ours): an update
  inserts its cell whole, to every player, and a player who joins later gets the whole list (OBSERVED: the official map
  grew as its players walked, a record added 85 to 300 blocks from its player, median 232). Each record is of its class's
  type (FACT: a lair 2, a recipe lair 3, a crowd lair 5, a large dungeon 1): a lair's, a recipe lair's or a crowd
  lair's record at its boss spot, the roster's (its first tag 4, else its first tag 3; OBSERVED, the official record
  stands at the quest chest's cell), a large dungeon's at its root's plug. A boss leaves its class's chest
  (biomes.yaml `props.chests`): a recipe lair's `chest_quest_recipe`, whose `recipe` tag gives each looter its
  biome's Recipe (data/loot_tags.yaml, a roll's `biomes`) and no piece.

With the private kits, 170 of the 173 kits that read assemble. With the three private folders, all 37 cut lairs of a
biome match a kit (OBSERVED: each the kit it was cut from), 3 of them recipe lairs, 4 Shadows Eve pumpkins and one
the crowd lair, in 7.5 s unoptimised, and the Novice, Adept, Master and Uber 2 worlds of the private test hold 95,
105, 84 and 74 dungeons in those rings, where they held 37, 39 and 40 with `world.dungeons` alone before the rows
(`crates/libretrv-world/tests/it/dungeons.rs`, gated on `TRV_DUNGEONS`, the archive's and the cut lairs' folders
joined by `TRV_DUNGEON_ARCHIVE` and `TRV_LAIRS`, counts only), holding 6 to 9 M cells at about 25 bytes a
cell; it gives each biome's lairs and large dungeons a hex beside its row's, the lair sites' points refused, by why,
and with every event live each biome's event kits in its draw. A ground keeps its dungeons' cells up to tuning.yaml's
`dungeons.cells_budget` (4 M cells, ours), the least recently read going first and the one being read always kept.
The kits' pieces are read from their files through one cache for every kit source, tuning.yaml's
`caches.piece_cells` (16 M cells, the least recently read going first), emptied after startup's lair links; a world's
encoded columns and its columns' cell classes have caps of their own there too (`caches.column_memo_mib`,
`caches.kept_class_columns`). What a cache drops is made again, the same, when it is read.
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
hex's large dungeon in its square, wider than its cell holds, its recipe lair and a lair once no recipe design is
left, each lair inside its cell, all apart and on their own floors, the lairs alone in Novice, fewer beside the large
dungeons with the gap, and none over steep ground but where the tuning allows it
(`a_hex_holds_its_large_dungeon_in_its_square_and_lair_sites_by_its_biomes_row`); a wall, a kit's stone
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
boss leaving the recipe chest (`an_admins_recipe_lair_shows_on_the_map_at_its_boss_and_leaves_the_recipe_chest`); the
portal rings (`dungeon_runs::tests::teleporters_ring_every_end_and_quest_portals_ring_tag_8_then_tag_11`), every
private kit's rings closing on their partners
(`private_kits_portals_ring_and_each_lands_on_its_partner`, 484 kits and 3,839 layouts with the private folders), our
exits and ways in (`dungeon_runs::tests::a_layout_without_quest_spots_leaves_an_exit_by_its_boss_to_its_entrance`,
`a_sealed_boss_room_whose_quest_portals_stand_outside_gets_an_exit_in_it`,
`a_sealed_boss_room_with_no_teleporter_in_gets_a_pair_from_the_entrance`, and over every overworld kit
`private_kits_every_boss_leaves_an_exit_and_every_sealed_room_a_way_in`), and a
cleared lair's portals through its sleep
(`a_boss_falls_leaving_its_chest_and_quest_portals_which_outlast_its_sleep`) and with their columns
(`a_dungeons_teleporters_go_again_with_their_columns_and_their_ids`).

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
  the median over 82 plots), but at most 2 over the ground just outside its lowest side: on a slope or a cliff's
  edge it sinks into the ground, as 40 % of a capture's 582 lots do, and a lot that would sink more than the
  deepest of them (31) is none. Its plot stands on the edge over the lowest ground outside (OBSERVED: 58 of 79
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

- **Ore** (section 8's generator, data/ore_layers.yaml's `ore_sky`): Crystallized Cloud (value 8) alone, in mounds of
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
  teleporters, standing from the first time a player is within 64 blocks, and tag 8 (the refuge alone) its quest
  portals' ring at its quest's end (section 9), when the archive's `poi/red_x` (29 × 29 × 6, upright) is stamped on top of it, centred, in one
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

## 11b. The tutorial world

A new account's first world while `world.tutorial` is on (docs/flows.md section 1): the official `$Tutorial`
world, store kind `tutorial`, world kind 0 on the wire. Its recipe is `Recipe::tutorial`
(libretrv_world::worlds, `Realm::Tutorial`), from data/adventure_worlds.yaml's `tutorial` list, OBSERVED in the
new-account capture's `WORLD_DATA` (conn 2, one world):

- the adventure worlds' grid (hexes of 115, noise 300, jitter 0.85, rings drawn), zone level 0;
- seven zones in the client's order: the Sea of Regret as a ring from 6 to 100, the start village's hex fixed at
  the origin (`startingzone_tutorial`), the two highlands templates weighted 10 from ring 6 and 4 from ring 2,
  and `peaceful_tutorial` weighted 1 everywhere, each with its template's layers, dungeon list, loot and f22/f26;
- players arrive on the spawn column (64, -64) (OBSERVED f15); the definition names it `$Tutorial`, scenario
  `adventureportal_tutorial` (`Adventure World`, the four global loot tables, `respawn_releasable`), mode 0.

**The start village and Sebastian** (the official server's points of interest; the install ships neither, FACT). The start
zone's dungeon list `target_adventure_start_tutorial` names its start point as an outpost's names its pad: data/kits.yaml's
`spawn_shrines` gives it the dungeon archive's `tutorial/e_g_start_adventure_tutorial` (67 × 48 × 98 with its own ground,
its plug at local (0, 12, −23) facing 2), placed as the spawn's shrine (section 6): its plug on the spawn column (64, −64),
unturned, so that each of its anchors stands where the capture's object stood (OBSERVED: Qubesly at (64.5, −40.5), the
feed trough at (53.5, −35.5), the horseshoe forge, the class changer, the hub portal, the barbershop, the novice bench, the
chest, the Loot Collector, the refiller, the two signs, Sebastian and his two idle copies, the rooster, chickens and bees,
16 of them checked at their captured cells, height included; the rooster stands a cell lower, the official one on its
kind-76 anchor, a cell trvd leaves out), its floor the spawn's plateau. The peaceful tutorial zone's list
`target_peaceful_tutorial_sebastian` gives each of its hexes within six rings of the spawn the archive's
`tutorial/peaceful_sebastian` (Sebastian and his horse), on the hex's site as another starting hex's shrine, and three of
each of the archive's `tutorial/mining_pit` pads (the pit with its mining cart and sign, the rock and the small rock, their
ore of kind 27 the mining step's) at points 20 to 52 blocks around it, none meeting another (OBSERVED: the pair in each of
the three hexes of the village's ring the capture saw, 9 mining carts and 26 mining signs; the split of the rocks and the
points ours). The start and peaceful zones' `peaceful_harvesting_tutorial` and `caves01_harvesting_tutorial` lay the
peaceful hills' plants, the sun bulbs the feed trough asks among them (data/harvest.yaml; INFERRED rates). Their NPCs and stations are the world's objects.
Without `world.dungeon_archive` neither stands (ours).

The ground is generated as an adventure world's from those zones (ours, the owner's answer): the zones' biome rows,
the official spawn layers of its zones (the start zone's `spawns_startingzone_tutorial` has no row: no open-ground
mobs in the village), starting lots in the start zone and lairs in the highlands and peaceful zones. The start zone's
row (data/shapes/peaceful.yaml `peacefulhills_falltrees`) is the peaceful hills with no cave lens, flat at 87 around
the spawn (OBSERVED, na: no cave in its hex, the village's plug at 88), so that the village and the Origin Portal
Potion's exit stand at the official height: the official spawn stands on the ground where it lies, which trvd's hills,
offset per world, do not reproduce, so the tutorial's takes the observed height. The zones'
f28 (`playereffects`, the tutorial's block hints) is not sent (ours). One tutorial world takes 32 players
(`travel::TUTORIAL_CAPACITY`, the owner's answer); the next login past that gets a new one with a fresh seed.
Tutorial worlds expire with `world.lifetime` and stop idle as adventure worlds do.

## 12. Coin game maps

A coin game's world (docs/flows.md, the hourly challenge) is no generated ground: the challenge's POI map of the
dungeon archive (`poi/E_G_minigame_collect_<Map>[<Author>]`, a 128-wide blueprint with no plug) is read as a
one-piece kit rooted at its own origin (`libretrv_content::dungeon::load_poi`) and stamped unturned with that origin
at (64, 90, 64) on pad 0 (`libretrv_world::pads::Pads::poi`), air everywhere else. OBSERVED, the captured
FountainIsland game: all 776 columns sent hold the blueprint's kinds unchanged at that offset (196 of 196 coins),
every stamped cell with bits 29 and 30, its gameplay tags left out, every other block entity kept. trvd keeps a
dungeon's carves and leaves out its anchors' objects as rooms do; a coin's body is rewritten in the server's form
(`libretrv_world::minigame::coin_body`, 52 bytes for nobody). Players stand on the map's spawn tags (37) plus
(0.5, 0.25, 0.5); FireAndIce and NeonTree have none, and their players stand on top of the map's centre column (ours).
The fountains' water is not run (the capture's 3,574 water changes are the flow's, which trvd does not start there).

Test: `a_map_stands_where_its_offset_puts_it` in `libretrv_world::minigame`.

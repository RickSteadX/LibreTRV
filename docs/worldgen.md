# World generation behind the plaza: a design

A read-only design study (2026-10-23) for [refactor.md](refactor.md), "After the refactor". A scratch probe
(kept outside the repository) read the live install's materials (103-457) and timed a prototype generator
on synthetic columns. Markers as in the docs. The choices D1 to D5 at the end have defaults, chosen in
refactor.md; the owner can change them.

Status, 2026-10-23: built as written, with the defaults of refactor.md (D1 column edges, D3 the relief
below, D4 no water and the hub's own look, D5 old edits stay). trove-world has the `worldgen` module and
`ColumnSet::with_plaza`; troved builds the hub's model with it when `world.map_beyond` is `generated`, the
default. `captured` keeps the path from before (D2), byte for byte: a unit test pins its output against
the tree before this work. Tested on synthetic columns only. M1 to M10 have not run on the owner's capture
yet (the env-gated test `private_plaza_measurements` in `crates/troved/src/world/columns.rs`), and the
owner's check of section 4 is pending. Where the build differs from the text:

- The recipe counts only solid cells without protection at the depths, the deep cell and the bottom
  layers, so an air pocket or a plaza cell under the edge's ground never becomes a layer. A depth without
  such cells takes the default recipe's cell, a bottom layer the deep cell.
- `ColumnSet::with_plaza` takes the entry's origins without a column (the manifest's stubs) beside the
  entry's and the file's columns.
- `H0` is the lower median of the edge's ground heights. A mode's tie goes to the smallest (kind, data,
  light).
- Above the chunk that holds a column's highest ground, a generated column has no cells, as the flat
  column has none there: those cells read as `AIR_CELL` (sky light 15), not as the copied air cell.
- The summary's missing origins are the origins no captured column holds among the 8-neighbours of the
  plaza's columns, and the holes no captured column holds.
- When the entry's map data goes out as captured (the 1 s fallback of flows.md section 3, step 3), its
  columns outside the plaza go out as captured too. An unfilled stub is left out then, so the client waits
  for that column as before. The spawn-burst filter of section 1 is not built: M9 counts the entities first.

## In short

- The plaza is the connected block of protected captured columns around the spawn, holes included;
  every other origin is generated.
- The generator is a pure function of seed, plaza and position: a noise heightmap that meets the plaza's
  outer ground at the seam, layers and light copied from the plaza's edge, the flat column's shells.
- It takes the flat column's place in `ColumnSet`; a column is made on a memo miss.
- New keys: `world.map_beyond` (`generated` by default) and `world.map_seed` (0 by default).

## 1. The boundary

What a capture holds (OBSERVED, hub capture of 2026-10-21, mining.md 2.4): of the entry's 62 columns, 49
carry field 4 = 1 with field 5, each with cells of bit 30 or kind 23; 13 carry field 5 alone and no such
cell. The entry holds 315,977 bit-30 and 272,583 kind-23 cells, the 931 captured columns past it 93,673
and 79,919 more, so the protected area reaches past the entry (INFERRED); that file kept no owners. FACT
(mining.md 2.2, 2.3): the client damages no cell with bit 30, no block harder than 300 (kind 23 has
500), nothing in a column another id owns.

troved's rule, at startup, over the entry's columns and those of `world.map_columns`:

1. A column is protected when it applies an owner other than 0 or holds a cell with bit 30 or of kind
   23. The cells decide where a file lacks field 4.
2. The plaza is the 8-connected component of protected columns that holds the spawn's column (origin 48,
   64 for `HUB_SPAWN_COLUMN`), plus every origin the outside cannot reach in 4-connected steps (holes).
3. When the spawn's column is not protected (another hub, a synthetic entry), the plaza is the entry's
   columns, as today, with a warning.
4. Protected components away from the spawn's are generated over, and counted.

The seam runs along column edges. Heights meet block by block (section 2). The plaza's records
(placeables, block entities) stop with its columns. The entry's captured block changes (5 in the hub
capture's entry) and block-entity updates (field 3, list 4) at generated origins are dropped, since they
would write captured cells into generated ground. Spawn-burst entities standing in a generated column
would float or sink; M9 counts them, and any there are left out. A manifest origin that no source holds
gets a generated column, so the client no longer waits for it at "Entering World". Where the plaza runs
into an origin the capture lacks, generated ground cuts it; the summary counts such origins and
check-config warns.

A boundary column keeps up to 15 blocks of the captured surroundings outside the wall. A cut at the
wall's foot can come later (D1): flood from the generated side through the outer columns' cell columns
without a protected cell, generate what it reaches, filter those records by position. M8 sizes it.

## 2. The generator

Deterministic on every run and machine: integer hashing (splitmix64), `f64` with add, subtract,
multiply, divide, floor and round only (exact under IEEE 754; no `sin`, `exp`, `powf`, `mul_add`), loops
over sorted coordinates. A change to the algorithm bumps the version in the profile id.

The height at block column (x, z):

    h = round(Hs + s * (H0 + A * n(x, z) - Hs)),   s = smoothstep(min(d, R) / R)

- n: value noise with a quintic fade, 3 octaves (wavelengths λ, λ/2, λ/4; weights 1, 1/2, 1/4), in -1
  to 1. Ours: λ 96 blocks, amplitude A 16 blocks, ramp R 48 blocks, h kept between the bottom layers + 4
  and 240.
- H0: the median ground height of the plaza's edge cells (M5); today's flat top when fewer than 32 have
  ground.
- d and Hs: the distance to the plaza and the seam height there, from the seam field.

In the probe (synthetic, release; OBSERVED) far heights run 75 to 101 around H0 = 88, neighbours differ
by 1 block at most, and a height costs about 90 ns.

The seam field, made once at startup:

1. Edge cells: the plaza's block columns with a 4-neighbour in a generated column.
2. Their ground: the top solid cell after skipping air and the small deco kinds 8, 9, 34 and 106, when
   it is unprotected and of a ground kind (1 dirt, 2 grass, 3 stone, 20 sand, 100 snow, 104 glowing
   grass); otherwise none (the wall, a building).
3. g: that ground clamped to H0 ± 16, or H0 without one, then averaged over the edge cells within 4
   blocks, which smooths steps along the seam.
4. A raster over the plaza's box widened by R holds per block column d (breadth-first from all edge
   cells, 8 neighbours, so Chebyshev) and the g of the edge cell that reached it first (ties to the
   lowest x, then z). Outside it s is 1. About 100,000 cells of 4 bytes.

Layers are copied from the plaza's edge, as the flat column copies its layers; nothing from the capture
goes into the code. Over the edge cells with ground the generator takes the most common cell (kind,
data, light) at depth 0, at each depth 1 to 8, over depths 9 to 30 (the deep cell) and at each y from 0
to 3, and the most common air cell 1 to 8 above the ground. A generated cell column is air above h, the
depth cells down to the first depth whose mode is the deep cell, the deep cell, and at y 0 to 3 the bottom
cells where they differ from it (bedrock if the hub has it; kind 15 is the third most common kind of the
captures, OBSERVED s9 section 3). Data words keep bits 0 to 23 only, so no bit 30 and no rotation (FACT
for the bit order, world.md 2.1). Without edge ground (synthetic tests): grass, three dirt, stone, all
value 0 (the highlands variants), and air with light 0x0F.

Light: open air takes the copied air cell, solids 0 (OBSERVED: low nibble 15 in 29.9 of 35.5 million air
cells, 0 in all but 60,798 of 141 million solid ones, s9 section 3). A heightmap has no overhang; caves
or trees later take what M7 shows for covered air.

Shells come from `ColumnData::generated`, as for the flat column: version 29, stamp 0, no anchors, no
records; each chunk gets the 78-byte fixed part of a captured chunk of its height and sort
(`ShellTemplate::from_shells`, no records first, the plaza column with the most edge ground first) with
its cell count set to its blocks (FACT: the client reads cells when that count is not 0).

The tint (since 2026-10-23): a fixed part's first sixteen floats are two fields at the chunk's 8
corners, first one field, then the other, corner `4 bx + 2 by + bz` (OBSERVED: neighbouring captured
chunks hold the same values where they meet, M12), which the client takes into the chunk's look (FACT,
research/protocol-map/world.md section 2.4). Copied, they broke the tint into squares at chunk edges
(owner check O7 again, 2026-10-23, OBSERVED on a screenshot). A generated chunk takes them from
`TintField`: per corner height, the plaza's value where the plaza has the corner, else the mean of the
plaza's values at that height weighted by `1/d^4`, `d` the distance in corners. So the tint meets the
plaza exactly and runs on smoothly, its neighbours agreeing at every shared corner. Not for the flat
column of `map_beyond: captured`, which is one blob for every origin.

Optional, both cheap:

- Water at H0 - 6 in valleys, sand (kind 20, value 1: `natural/piratesand`, the install's only sand)
  within 1 above it. Still water's data word and light are UNKNOWN (install: `gameplay/water` type 19
  value 0, `deepwater` 0x10), so it waits for M11.
- A biome look (D4). A terrain kind's data word is a variant the client indexes (FACT, mining.md 2.1,
  health per variant), and the install's `placeable/block/natural/` items name one per biome (FACT,
  read 2026-10-23), grass/dirt/stone: highlands 0/0/0, undead 1/1/1, peaceful 2/2/2, fae 4/3/3, dragon
  5/4/4, frontier 6/5/5, candy 7/6/7, radiant 9/8/9, dino 12/10/15; tundra has stone 6 and snow (kind
  100). The names match the exe's 18 `biome_*` world types and, as a cross-check only, the third-party
  project's challenge biomes. The default copies the hub's own words.

## 3. Integration

trove-world:

- A module `worldgen`: `GenSettings {seed}` with the constants above as consts, `Recipe`, `SeamField`,
  and `Generator {settings, recipe, ground, seam, template}` with `height(x, z)`, `cell(x, y, z)`,
  `column(origin) -> ColumnData` (its 16 × 16 heights, then `ColumnData::generated`) and `profile()`;
  beside it a pure `plaza(columns, spawn) -> PlazaCut {kept, components, holes, missing}`.
- `ColumnSet`: `beyond` becomes `enum Beyond {Flat(Arc<ColumnData>), Generated(Arc<Generator>)}`.
  `ColumnSet::with_plaza(entry, captured, spawn, settings)` keeps the plaza's columns only, keeps every
  entry origin in `entry_origins` (all go out at the entry) and returns a `PlazaSummary` of counts and
  heights. `column()` and `columns()` stay the plaza's, so `tool_max_health` finds owner 0 behind it.
- `ColumnTerrain`: `cell_at` asks the generator at an origin the set lacks, `top_solid_y` its `height`;
  the spawn stays on the plaza. `encode_column` looks in the memo first and makes the column only on a
  miss. A generated column has one memo key for both variants (`open_cell` changes none of its cells and
  baked cells ignore the variant) and no owner (field 4 out, field 5 false). The profile id becomes
  `columns/2 ... beyond=gen/1 seed=... h0=... recipe=<hash> seam=<hash>`.
- Memory: the seam raster, recipe and template; columns live as blobs in the 64 MiB memo, about 1 KB
  each in the probe. A column takes about 0.55 ms to make and 0.42 ms to encode (probe, release;
  OBSERVED): a tick's 16 cost some 16 ms of the store thread on misses.
- Optional: `ColumnViews::queue_resend` skips generated origins, whose bytes no switch changes.

troved:

- `HubModel` decodes the entry's and the file's columns as now and builds the set with `with_plaza`;
  the block-entity updates of generated origins go.
- `columns::entry_map_data` encodes every entry `WORLD_MAP_DATA` from the model (today an origin the
  model lacks goes out as captured) and drops captured block changes at generated origins;
  `fill_manifest` adds an empty `WORLD_MAP_DATA {x, z}` for a manifest origin no source holds, which the
  model then fills.
- `warm` also encodes the generated origins within the streaming radius of the spawn column, about 525
  at 192, on up to 8 threads; tests use small radii.
- Configuration: `world.map_beyond` (`generated` by default; `captured` keeps today's captured columns
  and flat ground) and `world.map_seed` (an integer, 0 by default). `world.map_columns` stays: it brings
  the plaza's columns past the entry; its other columns are counted and dropped. Startup and
  check-config print the `PlazaSummary`.
- Unchanged: streaming and unloading (origins only; a column sent again is the same bytes); the
  protection switch (generated ground is open in both variants); edits and placed objects (baked in as
  for the flat column); the spawn. Old edits behind the plaza keep their positions on the new ground;
  the profile id changes and the world logs its warning (D5).

Order: after O7 and the column deletion, M1 to M10, then trove-world, troved and the owner check;
`captured` and the flat column go afterwards if the owner agrees (D2).

## 4. Tests

Synthetic only. trove-world:

- `the_plaza_is_the_protected_columns_around_the_spawn`: a protected 3 × 3 (bit 30, kind 23, or an owner
  alone), a hole, a ring outside, an island away; the 3 × 3 and the hole are kept; an unprotected spawn
  falls back to the entry.
- `generated_ground_is_deterministic`: same heights and blob twice, at negative and ±4096 origins;
  another seed changes heights and the profile id.
- `the_ground_meets_the_plaza_at_the_seam`: edge ground at 70 and 90; next to the plaza the height is
  within 1 of the smoothed g, past R it varies within H0 ± A.
- `generated_columns_follow_the_recipe`: cells by depth, light, no bit 30 or kind 23, cell counts, no
  anchors or records, the template's fixed parts; the blob decodes to `to_kiwi`.
- `cell_at_and_the_encoded_column_agree`, `one_blob_in_both_variants_without_an_owner`,
  `the_memo_stays_within_its_budget`, `edits_in_generated_ground_are_baked_in`.

troved: `map_stream.rs` walks a trove-client 400 blocks east from a synthetic plaza: the plaza's columns
as the model encodes them, the rest generated, heights varying, the same bytes on a second connection;
host tests for a refusal in generated ground and a protection switch; an `entry_map_data` test for the
dropped block change and the manifest stub; config tests for both keys.

Owner check: "Walk from the spawn out past the plaza's wall and keep going for a minute: is there grassy,
rolling land behind the wall that meets it without a gap or a cliff, while the plaza looks as before?"

## 5. Unknowns and measurements

Results, run by hand on 2026-10-23 on the owner's hub capture (`private_plaza_measurements`; counts,
heights and kinds only, OBSERVED):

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
- M12 (2026-10-23): the plaza's chunks agree at every shared corner, side by side 1,840 of 1,840 and
  stacked 1,020 of 1,020, and the generated side of all 672 plaza faces against generated ground agrees
  too. Over all 14,896 chunks of the hub capture: 99.6 % of the sideways pairs agree, every stacked one;
  both fields spread over 0 to 1 (median 0.50 and 0.52), change 0.02 to 0.03 per corner sideways and up
  to 0.24 between two heights.
- Cost (release): the model in 0.07 s, the 693 columns within 192 blocks of the spawn encoded in 0.09 s.


- U1, answered by the client's code (2026-10-23, research/protocol-map/world.md section 2.4): a chunk's
  fixed part is two groups of eight floats and a colour copied into the chunk's look, a byte that picks
  the default cells of a chunk without cells, a word and the cell count, which is only tested for zero;
  none of it decides whether a chunk is drawn (INFERRED), so copied fixed parts read like captured ones.
  The holes O7 found came from streaming (section 2.4 there: troved never sent a column twice, and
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

Private measurements on the owner's hub capture (entry file and map-column file, read in place by an
extension of the env-gated `private_entry_columns` and `private_map_columns`, run by hand): counts,
heights and kinds only, no positions or data words, output to the terminal or `/dev/shm`.

- M1: columns by source (entry, file) × owner (applied and not 0, not, unknown) × protected cells.
- M2: protected components: count, sizes, Chebyshev distance in columns from the spawn's column; plaza
  columns with a neighbour origin the capture lacks.
- M3: holes filled; the plaza's box in columns; plaza columns; entry and file columns replaced.
- M4: manifest origins no source holds.
- M5: edge cells and how many have ground; ground heights (minimum, p10, median, p90, maximum) against
  today's flat top; the tops of edge cells without ground.
- M6: the recipe: kind of the most common cell at depths 0 to 8, 9 to 30 and at y 0 to 3, with counts and
  whether each data word equals its depth's mode; the air light's low nibble and high bits.
- M7: covered air (a solid above it): its low nibble and high bits.
- M8: per plaza edge column, the cell columns the outside reaches without crossing a protected one.
- M9: in generated columns: the entry's block changes, block-entity updates, spawn-burst entities.
- M10: per height, plaza chunks with and without cells and with records; distinct colours and words of
  their fixed parts.
- M12: plaza chunks side by side and stacked that agree at their shared corners, and plaza faces
  against generated ground whose generated side agrees.
- M11 (water only): in S1's adventure-world columns (conn 255), kind-19 cells, their data words by count,
  light nibbles and the kinds below; kind 20's data words.

M5 checks H0 and sets A, M1 to M3 and M8 confirm the rule, M9 decides the entity filter.

Decisions the owner may want a say in: D1, the cut at column edges or at the wall's foot; D2, whether the
captured surroundings stay as an option once the check passes; D3, the relief (16 blocks up and down,
hills about 100 blocks apart, 48 blocks of gentle ground next to the wall); D4, water and a biome look;
D5, what happens to old edits behind the plaza.

## 6. The adventure ground

Built on 2026-10-26 for adventure worlds (step W4 of [worlds-plan.md](worlds-plan.md)): `trove_world::adventure`,
whose `AdventureGround` makes every map column of a world of a tier, and `ColumnSet::adventure`, which puts it
behind a `ColumnTerrain` as the hub's generated ground is (section 3). The ground is a pure function of the world's
tier, seed and recipe version and the position; its profile id is `adventure/1 tier=... seed=... recipe=...`.

### What decides a block column

The zone the client's own layout gives the column's centre (`trove_world::zones`, the port of
[research/w2-zone-layout-and-map.md](research/w2-zone-layout-and-map.md) sections 3 and 4) gives its biome, and
the biome its ground. The map draws the same zones (w2 section 5), so the ground under every cell of the map is
that cell's zone's: parity by construction.

- **Height**: each biome has a field, its base plus its relief times three octaves of value noise of its
  wavelength (the hub ground's noise, section 2), the rolling ground, plus its hills (since step W7d,
  `adventure::Hills`): where a slower noise of their own passes a level they rise over the rolling ground to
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
ridges' height and cliffs' share (the cliff noise's level lies 0.4 less this) are step W7d's, every terrace 12
blocks:

| Biome | Base | Relief | Wavelength | Hills: height, dells, wavelength, level, rise, ridges, cliffs | Surface, soil, stone |
|---|---:|---:|---:|---|---|
| sea (the edge ring) | 40 | 6 | 128 | none | sand, sand, stone 0 |
| highlands | 98 | 12 | 112 | 40, 0, 160, 0.15, 0.4, 30, 0.5 | grass 0, dirt 0, stone 0 |
| peaceful hills | 84 | 6 | 128 | 54, 18, 96, 0.37, 0.3, 0, 1.0 | grass 2, dirt 2, stone 2 |
| cursed vale | 90 | 12 | 96 | 36, 10, 144, 0.15, 0.35, 20, 0.3 | grass 1, dirt 1, stone 1 |
| fae forest | 94 | 14 | 96 | 36, 0, 128, 0.10, 0.4, 0, 0.15 | grass 4, dirt 3, stone 3 |
| desert frontier | 82 | 8 | 96 | 32, 10, 128, 0.15, 0.15, 0, 0.6 | grass 6, dirt 5, stone 5 |
| permafrost | 104 | 5 | 128 | 50, 0, 144, 0.36, 0.3, 20, 1.0 | snow (kind 100), tundra dirt (kind 102), stone 6 |
| candoria | 102 | 14 | 48 | 50, 0, 144, 0.20, 0.35, 10, 0.7 | grass 7, dirt 6, stone 7 |
| dragonfire peaks | 104 | 14 | 144 | 60, 0, 192, 0.10, 0.45, 40, 0.5 | grass 5, dirt 4, stone 4 |
| radiant ruins | 92 | 12 | 96 | as the cursed vale's | grass 9, dirt 8, stone 9 |
| saurian swamp | 66 | 8 | 96 | 30, 0, 160, 0.30, 0.3, 0, 0.3 | grass 12, dirt 10, stone 15 |
| sundered uplands, upper / lower | 129 / 66 | 3 / 3 | 96 / 72 | none | grass 9, stone 17, stone 17 / stone 17 |

The rolling ground's relief over its wavelength stays small, so its steps are a block or none; the hills' flanks
step two blocks and more here and there and their terraces end in cliffs. Before step W7d the ground was the
rolling field alone, its relief 3 to 18: troved's surfaces spread 8 to 17 blocks from their tenth percentile to
their ninetieth, their highest 10 to 27 above the median, with no step over two blocks, where the official
worlds' spread 7 to 41 and peak 24 to 95 above it, with cliffs; the owner's playtest found the ground too flat.
Measured with a scratch probe on troved's own ground (six worlds of tiers 0 to 15, every sixth block column of
each, land only), as the private measurement reads the official ones, the surfaces' tenth percentile, median,
ninetieth and highest, and the steps between neighbours of a block or none and of nine or more:

| Biome | troved, W7d | Official (OBSERVED) |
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

OBSERVED with the env-gated `crates/trove-tools/tests/private_ground.rs` (`TROVEPS_PRIVATE_GOLDEN`), run by hand
on 2026-10-26 on S1, c1 and the capture of 2026-10-26, counts and heights only. Per biome, the zones of one biome
path together; the surface is a column's highest cell of a ground kind or water:

- Surfaces: the highlands of three worlds lie at a median of 99 to 108 (tenth percentile 92 or 93, ninetieth 115 to
  133), the peaceful hills at 83 or 84, the frontier at 78 to 93, the tundra at 104 (snow on 93 % of it), the
  candy biomes at 102 to 104, the two-level biome at 128 to 131 and 63 to 69. One candy biome lies on nothing at
  27 % of its columns: they show the bedrock.
- Under the surface: the first stone lies a median 7 or 8 blocks down in every land biome (tenth percentile 4
  or 5, ninetieth 10 or 11). The candy biomes' underground is coloured blocks (kind 21) to the bedrock; troved's
  candy ground has the install's candy stone instead.
- Steps between neighbouring surfaces: one block or none at 92 to 98 % of the pairs, two or fewer at 95 to 99 %,
  nine or more (cliffs) at 0.4 to 1.7 %; 4.0 % in the two-level biome. The surfaces per biome, the tenth
  percentile, median, ninetieth and highest, are in the table above (rerun on 2026-10-26 for step W7d; the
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
  4 blocks of it at 57.5 to 62.1 % of the crossings. troved's switches on it.

### What stays ours or the server's

No overhangs but a cave's mouth. Trees and decorations came with W5 (section 7), caves and ore with W6 (section
8). The official two-level biome's upper level overhangs its lower one; troved's is a heightmap with cliffs. The
hills' shapes are ours: the official generator's are the server's, and troved matches what the goldens count, not
their shapes. The client's alternate biomes (zone f20) stay unused, as in the official worlds.

### Cost

In a release build: an adventure world's ground made in 0.09 ms; a column in 0.84 ms and encoded in 0.50 ms,
about 1.1 KB; a height in 1.2 µs (a scratch probe on 256 columns of an Uber 12 world). With step W7d's hills a
height takes 1.7 µs. Columns go through the memo of `ColumnTerrain::encode_column` as the hub's do.

### Tests

trove-world, synthetic only: every biome's cells are the install's; the ground is deterministic and another seed
changes it; on lines across tiers 3 and 15 every column shows its own zone's ground and the surface switches at
every border between two biomes and nowhere else; heights step one block or none at 95 %, nine or more at 2 % at
most, and steeper than two at one border step in twenty at most; each land biome of a Novice and a Master world
spreads 7 blocks or more from its tenth percentile to its ninetieth and peaks 25 or more above its median, with
cliffs in the biomes the goldens hold; a
column's cells are those `cell` gives one by one; the floor's two forms; the sea's water and sand; the spawn's
plateau; the two-level biome's lower level in 15 to 35 % of its columns, below its upper one and never outside its
zones; an adventure set's columns, spawn, profile id and memo. trove-tools: the private measurements, whose
synthetic twin measures troved's own ground and gets back its plateau, soil depth, sea level, water light and
floor.

## 7. Trees, plants and decorations

Built on 2026-10-26 (step W5 of [worlds-plan.md](worlds-plan.md)): `trove_world::adventure::decorations`. What grows
on an adventure world's ground is the install's environment blueprints (`blueprints/e_*.blueprint`), written into
the map columns as their voxels' cells, as the official worlds write their trees.

### What the official worlds hold

OBSERVED with the env-gated `private_growth_of_the_official_worlds` in `crates/trove-tools/tests/private_ground.rs`
(`TROVEPS_PRIVATE_GOLDEN` and `TROVE_INSTALL`), run by hand on 2026-10-26 on S1, c1 and the capture of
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

### What troved grows

- **The cells**: a blueprint voxel of type 18, 21, 54, 55 or 56 writes a cell of that kind, data `0xRRGGBB`, light 0
  (`voxel_cell`), glass and glow with wire bit 29, which gives no item, as every official one has it
  ([research/drops.md](research/drops.md) section 1); a broken kind-21 voxel gives the primal of its colour.
  Anchors, markers, water and lava stay out.
- **What grows where** (`Biome::growth`): the highlands, peaceful hills, candy biomes and frontier grow the
  blueprints the official worlds do, weighted by their counts, at their densities; the cursed vale the install's
  undead trees, weighted as around the hub of Shadows Eve; the fae forest, permafrost, dragonfire peaks, radiant
  ruins and saurian swamp grow blueprints of their families, ours. The sea and the two-level biome grow nothing.
- **Where**: a grid of 24-block squares, each holding at most one decoration at a spot of its own at least 4 blocks
  from its sides, so two spots lie 9 blocks apart or more. A square's spot grows when a draw falls under the
  biome's density times the square's area, its blueprint drawn by weight and turned by a quarter turn drawn too.
  It does not grow on the shore or the sea, within the spawn's plateau and ramp and the decoration's reach, or
  where any corner of its footprint lies in another cell of the layout. A cell is convex, so the footprint lies
  in the spot's cell, inside its zone, and the map's borders stay the ground's.
- **How**: the origin stands in the cell above the surface; the decoration's cells fill only the air, never the
  ground or the water, so roots stay under the ground; where two meet, the earlier square in grid order holds the
  cell. A decoration's cells are blocks for the instance (`AdventureGround::solid`, `top_solid`), as the client
  shows them.

The ground's version names what it holds (version 2 the decorations, 3 the plants, 4 the caves and ore of section
8, 5 their narrower mouths), and its profile id names a digest of the decorations it was given.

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
- **troved** (`Biome::plants`): those plants at those shares where a capture holds the biome, the `smalldeco`
  items of the biome elsewhere (ours). A column's own draw picks at most one; it stands above the surface but on
  the shore, under the sea or within the spawn's plateau, a turn drawn too, light 15, and its chunk gets a block
  entity on it with the body `1E` (`ChunkRecords::encode`, `ColumnData::set_records`). A decoration's cell takes a
  plant's place, and its block entity goes with it. A plant is a block for the instance, as a captured column's
  model cells are.

s9 section 5 had left the tail's form UNKNOWN because it read the columns two bytes off
(research/protocol-map/world.md section 2.2, fixed since). The old goldens' columns that the earlier redaction
kept are whole: their model cells carry their block entities as the new capture's do.

### Cost

In a release build with the install's 86 decorations: a column made in 1.31 ms (0.84 bare) and encoded in 0.46 ms,
about 1.25 KB; the decorations read from the install in about 0.1 s. The plants add a draw per block column.

### Tests

trove-world, synthetic: a voxel's cell and the kinds kept; placement the same every time, every footprint inside
its zone, on the ground above the shore and away from the spawn, spots 9 blocks apart, each biome within 0.5 to 1.2
times its density; the decorations' cells only in the air, the ground and water as without them, a column's cells
and the cells read one by one alike, a trunk solid and the top over it; only the decorations given grow; the column
model's block, top and encoded cell of a tree. Install-backed: every name of every biome's growth is a blueprint of
the install that keeps cells, all of the kept kinds, within 25 blocks of its origin, and a Novice world grows them.
Plants: each one of its biome's, above a surface not of sand, turned, in the sky's light, with its block entity
and the empty body, and no other block entity in the column; each biome within 0.6 to 1.2 times its share; none
on the plateau. trove-content: the records encode as the chunk reader reads them. trove-tools: the private
measurement, which also counts the plants and the model cells' block entities, and its synthetic twin, which finds
every decoration the ground placed in its columns, by name, and every plant with its empty block entity.

## 8. Caves and ore

Built on 2026-10-26 (step W6 of [worlds-plan.md](worlds-plan.md)), reworked the same day after the owner's
playtests (steps W7b and W7d): `trove_world::adventure::underground`, and the ore's drop in `trove_world::drops`.
Under an adventure world's surface run caves, and the resource block lies in clusters, buried, on the caves'
walls and on the ground, some with souls mixed in.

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

The souls (FACT, step W7d): of the install's twelve `item/crafting/*soul*` items, two come from ore. The Somber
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
`crates/trove-tools/tests/private_ground.rs` (`TROVEPS_PRIVATE_GOLDEN`), run by hand on 2026-10-26 on S1, c1 and
the capture of 2026-10-26, counts and depths only; the adventure worlds of zone levels 0, 0, 3, 5 and 12, per
biome, a depth counted from the column's highest ground cell:

- **Ore**: 0.007 to 0.028 cells per block column in the land biomes, fewer in a frontier (0.004), the spires
  (0.002) and the neon city (0.001); at a median 14 to 30 blocks down (the two-level biome 64, its lower level),
  at the ninetieth percentile 21 to 60; in clusters (6-connected) of a median 1 or 2 cells, at the ninetieth
  percentile 3 to 17, the largest 9 to 67. In the worlds of level 0 all of it is common, but for cinnabar
  (value 9) in one world's second highlands (5 %) and its spires (35 %). In the worlds of levels 3, 5 and 12,
  63 to 75 % common, 4 to 30 % uncommon, up to 15 % rare, 1 to 28 % fire, up to 2 % star; the tundra adds 7 %
  ice, the two-level biome 4 % of value 29 and 8 % of value 30. No ore cell carries a block entity.
- **Souls** (a scratch probe, step W7d, the ore's 6-connected clusters of whole worlds): value 4 lies in 2.4 to
  3.9 % of the clusters of three worlds above Novice (14 of 574, 16 of 412 and 15 of 560), mixed into a cluster
  of other ore in 43 of 46 cases, one cell in each but for three clusters with two; in the three Novice worlds
  one cluster of 3,777 holds it. Value 7 shows nowhere: no golden holds the cursed vale.
- **Caves**: covered air, an air cell under its column's highest ground cell, holds 0.6 to 10.1 % of the land
  biomes' ground (the spires 0.1 %, the neon city 0.3 %, the two-level biome 25 %, its upper level over its
  lower one), at a median 11 to 24 blocks down, at the ninetieth percentile 15 to 48, at light 0 in 65 to 100 %
  of its cells. Caves, 6-connected covered air of 8 cells or more, number 3.2 to 11.6 per 10,000 block columns,
  and 47 to 100 % of them open to the sky: one of their cells lies beside or under a cell above its column's
  ground.
- **Where the ore lies** (the same measurement since step W7b, which counts the ore above the surface too):
  0.006 to 0.018 ore cells per block column in all; in the land biomes 9 to 37 % of them stand on the ground
  (above its highest ground cell), 15 to 40 % line the caves' walls (beside covered air) and 45 to 57 % lie
  buried. Per 1,000 block columns, 0.35 to 1.65 clusters stand on the ground, of a median 1 to 4 cells, reaching a
  median 1 or 2 blocks above it (OBSERVED with a scratch probe); 0.4 to 4.6 line cave walls, of a median 2 to 5
  cells, the largest 15 to 49; 0.7 to 3.6 are buried, of a median 1 cell.
- **Surfaces** (`private_ground_of_the_official_worlds`, the same goldens): the biome's grass tops 63 to 94 % of
  the land biomes' columns, stone 1 to 29 % and soil up to 14 %.

### What troved carves and places

- **Caves** (ours): two fields of 3D value noise, two octaves each, the longest wavelengths 36 blocks across and
  24 up; a cell under the surface is carved where the sum of their squares lies under the square of its column's
  radius. The fields are sampled every 4 blocks and read between the samples trilinearly, so that a column and a
  cell read alone agree. Since step W7b the caves come a quarter as often and bigger: they run only in cave
  regions, where a noise of 224 blocks' wavelength passes a level (12 to 17 % of the land, fading at the
  edges), 1.9 times as wide as their biome's radius (`Biome::caves`, 0.13 to 0.20; none in the sea and the
  two-level biome), and only under ground at least 12 blocks above the sea. A cave stays at `y` 6 and above, ends
  44 blocks down, narrowing over the last 12, and runs neither within 52 blocks of the spawn (the plateau, its
  ramp and 16 more) nor under the shore. A sheet of ground three blocks thick or less between a cave's cells
  above and below is carved too, as it would float.
- **Mouths** (ours, step W7d, after the owner's playtest: the passages of step W7b looked like staircases, hung in
  the air and ended in a bowl): a cave keeps a roof of 6 blocks under flat ground, which thins as the ground's
  slope, the steeper rise across 2 blocks either side along x or z, grows from 0.45 to 0.9 blocks a block, and is
  gone once thinner than 3. There a tunnel that meets the hillside opens it: the mouth is the tunnel's own end,
  cut by the slope, with the cave's floor under it, so there is no seam, no passage and no bowl. A column whose
  opening would drop more than 6 blocks keeps a lintel over the rest, as thick as the excess, 3 to 6 blocks, so
  that a mouth is walked into, never fallen into; one that would open less than 3 keeps its cells, so that a
  tunnel that only grazes the hillside leaves no dent. An opening is a mouth only if, with the openings it joins
  (neighbours whose floors lie at most a block apart, 400 columns at most), it leads out to ground no higher than
  a floor beside it and in to a cave under cover, two blocks high from a floor beside it; else its cells stay, a
  hole or a dent with no cave behind it. A column that a cave does not open keeps 3 blocks of ground over it at
  least, so that its neighbours' on a slope meet it; and a roof or lintel beside an opening that no neighbour as
  high or higher holds, its ground's top meeting this one's and higher or thicker, stands on the cave's floor as a
  pillar, so that nothing floats. The caves' cells are air of light 0; a mouth's open to the sky take the sky's
  light 15 (INFERRED, as the air above the ground does), and no plant, decoration or surface ore grows on them.
- **Ore** (ours, shaped on the observed): three kinds of cluster, each cell of one ore by a draw of its own at 60 %
  within its radius:
  - buried: a spot in each square of 12 blocks holds one at a chance of 0.18 (none in the sea), its centre 1 to
    48 blocks under the surface there, its radius 0.8 to 2 blocks; never the surface, the floor, `y` below 4 or a
    cave's air;
  - on the caves' walls: a spot in each square of 12 blocks in a cave region holds one at a chance of 0.6, as deep
    as the caves run, 2.5 to 4.5 blocks wide, its cells ore only on a tunnel's wall (within 1.2 times its radius);
  - on the ground: a spot in each square of 28 blocks holds one at a chance of 0.45 (none in the sea, on the
    shore, on a mouth or within the spawn's plateau and ramp), its centre half a block to a block above the
    surface, its radius 0.9 to 2.4 blocks: whole above the ground and resting on it, so that no cell floats, and
    sinking into it, the surface cell included. A decoration's cell keeps its place; the ore takes a plant's.
- **Values**: drawn per cluster by the world's tier and the biome (`ore_values`). The install has no table by
  tier (its texts name biomes only), so the mixes are the goldens': Novice 97 Shapestone to 3 cinnabar in the
  highlands; from Master up 70 % common, 22 % uncommon and 8 % rare, ice in the tundra, values 29 and 30 in the
  two-level biome, 3 % cinnabar in the highlands; the star comes as a soul since step W7d. Adept (85 common, 15 uncommon) and Expert (75, 20 and 5
  rare), which no golden holds, step between (ours). Above Novice, fire ore comes inside the clusters, as the
  install says: 5 % of their cells, 25 % in the dragon biome (`Biome::fire_vein`). The cell is kind 27, the value
  its data, light 0.
- **Souls** (step W7d, the owner's rule): above Novice, a cluster of any of the three kinds holds a soul at a
  chance of 2 %, and each further one at 50 %, a chain, six at most; the first takes the cluster's own ore cell
  nearest its centre, each next a neighbour of the last that is the cluster's own too (on a cave's wall for a wall
  patch, as the caves under its spot run). The soul is the somber soul (value 7) in the cursed vale and the
  golden soul (value 4) elsewhere, none in the sea (`Biome::soul`). The goldens hold no soul in Novice worlds and
  a second in 3 of 46 clusters, where the owner's chain gives one in two (OBSERVED, above).
- **What troved's own ground measures** (the same measurements' synthetic twins, troved's columns written as a
  session, scratch probes over eight worlds' 1,048,576 block columns each, tiers 0 to 15, and the unit tests):
  around a mouth of a Novice world (36,864 block columns) covered air 4.5 % of the ground, at a median 22 blocks
  down, 2.2 caves per 10,000 block columns, 62 % of them open, and ore 0.040 per block column, 26 % on the
  ground, 22 % in the caves' walls, the rest buried. Since step W7d 0.01 to 0.14 % of the land's block columns
  open, in 6 to 107 mouths per 1,048,576 block columns, a mouth's opening a median 3 to 11 block columns (the
  hillside cuts the tunnel, so most of a mouth is its face), the largest 88 to 144; before, 0.18 to 0.87 % in 35
  to 157 passages. Nothing floats over the caves: over 4,800 map columns of five worlds no solid cell within 12
  blocks of the surface is cut off from the ground; deeper, inside a hall, a piece thicker than 3 blocks still
  can, 1 or 2 per 262,144 block columns.
- **The mouths before step W7b**: kept wide up to the surface (step W6), the caves opened 10 to 13 % of the land's
  block columns, and on the owner's rig the real client's player walked into a pit 18 blocks deep 60 blocks from
  the spawn; narrowed to 0.6 of their width at the surface they opened 1.3 to 2.8 %, and the owner's playtest
  found them still too many, often only a dent in the grass, and dropping straight like a ravine. A first try of
  step W7b sloped a funnel 6 blocks deep over the tunnel at sparse places; on the rig the player walked down its
  rim and fell 30 blocks into the hall under it, so the mouth became a passage down to the cave's floor. On the
  rig (2026-10-26) the real client's player walked into a mouth and down its passage, 6 blocks down over 6 along.
- **The drop**: breaking an ore gives its breaker one of the item of its model's name (`drops::of_ore`, called
  by `Registry::break_blocks` once the block goes, through gear's `Registry::drop_loot`). That the model names the
  item is INFERRED, and the count is ours until a capture shows a mined ore (worlds-plan.md section 4, step 7):
  one a block. The souls (values 4 and 7) give `crafting/goldensoul` and `crafting/darksoul`, and the other
  models without an item give nothing.
- A cave's cells are air for the instance as for the client (`AdventureGround::solid`); under an opening a
  column's top is its shaft's bottom, over surface ore its top cell (`AdventureGround::top_solid`).

The ground's version is 14 (`adventure/14`).

### What stays ours

The carving, the mouths and every rate and shape. The official caves' generator is the server's; troved matches
what the goldens count, not their shapes. The two-level biome's overhang, and the cave harvesting layer the official zones
name (research/w3-world-data-and-content.md section 5), stay out.

### Cost

In a release build with the install's 86 decorations: a column made in 1.3 to 1.5 ms and encoded in 0.49 ms,
about 1.4 KB; since step W7d, without decorations, 1.4 to 1.9 ms. The caves' samples are kept per column, and a
cell read alone costs one column's profile and its lattice cell's samples. A column's heights, its caves before
their opening is judged and its openings' judgements are kept while it is made: a column in a cave region reads
its neighbours' heights for its slope, and an opening the openings it joins. A cell read alone takes 4 µs on
plain ground and 8 to 11 µs around a mouth; the ground keeps the caves of the last 65,536 columns read alone, as a
body moving reads the same few columns again and again.

### Tests

trove-world, synthetic: over 144 map columns of a Master and a Novice world, caves only in the biomes that have
them, above the floor, away from the spawn and the shore, on ground high enough, within their depth, under 3
blocks of ground at least or open to the sky up from a drop of under 6, covered air of light 0; ore of a model
the client knows, of the tier's values, fire in the higher tier's veins, a tenth or more of it on the ground,
resting on it, and a twentieth or more on the caves' walls; covered air 0.5 to 10 % of the land ground, ore 0.006
to 0.05 per block column, openings under a fiftieth of the land, and nothing grown on them; at a dozen openings
of a Novice and a Master world, a drop of 3 to 6 onto ground, a slope of 0.45 or more, a neighbour's floor at
most a block above, a way in through the openings joined to a covered cave two blocks high, and the cells read
alone as the column holds them; nothing within 12 blocks of the surface cut off from the ground around two
worlds' openings; souls in 1.2 to 3 % of the clusters of three worlds above Novice and none in a Novice world's,
a second in 30 to 65 % of them, each next to the last, of the biome's soul, taking their cell whatever the draw;
the tier's and biome's ore values and the models' table; a cell read alone as its column holds it, down to the
floor, through caves and ore; the spawn's ground uncarved; the column model's cave air, ore block and opening.
trove-world, the registry: an ore broken goes to its breaker's inventory as its item, stone gives Primal Grey.
trove-tools: the private measurement and its synthetic twin, centred on a cave's mouth, which finds the ore the
columns hold, on the ground and in the caves' walls too, dark covered air at a few per cent and open caves.

## 9. Dungeons

An adventure world's dungeons are kits of pieces assembled by the client's generator's rules
([research/w11-dungeons.md](research/w11-dungeons.md), `trove_world::dungeons`) and placed by troved's own rules
(`trove_world::adventure::dungeons`, all ours):

- Each hex of the layout whose zone is a biome's, outside the starting region, holds dungeons by its biome's row
  (data/biomes.yaml `dungeons`): from the row's first tier on, a large dungeon at the row's chance, then 0 to 5 lair
  sites by the row's weights, each a recipe lair at the row's share (two a hex at most, while a recipe design is
  left) or else a lair. A value is the biome's own where its captures reach the line, else today's (0.5, one site
  at 0.5, recipe lairs drawn among the lairs): Frontier, Candy and Dragon (but its empty share) have their own,
  from the Shadows Eve weeks, Highlands its lairs, mostly from Novice, and its recipe share, from those weeks,
  Peaceful the Lost Isles', Tundra its recipe share, and Novice Highlands has no large dungeon. The kit is
  one of its biome's: those of the owner's folder `world.dungeons`, each in the biome its name says, and of the
  dungeon archive, or troved's own lairs from the install's blueprints without either, and the captured lairs of
  `world.lairs`, each in the biome its name's first word says (outposts in none), held by its own box. A hex draws its
  designs without repeats, a design first, then one of its variations. Each is assembled with a seed of the hex (up to
  three tries): the large dungeon with its root's plug at the hex's site, one cell above the ground there; a lair at
  the first of up to 8 points drawn evenly in the hexagon about the site where its footprint stays 6 blocks clear of
  the hex's other dungeons, its boss spot 92 blocks or more from the large dungeon's plug, and the natural ground
  under it rises and falls by 16 blocks at most (tuning.yaml `dungeons`).
- With `world.dungeon_archive`, the dungeon archive's `lair` and `shrine` kits load too, each named by its path
  (`lair/candy/cookie`), in its land folder's biome, with its path's class (data/kits.yaml). A kit stays out of every
  draw, placeable by name only, without a biome or boss spot, with the five-star tag 77, as an archive kit with a
  piece that did not load, as a copy of an earlier source's kit, or where data/kits.yaml leaves it out (the owner's,
  `*_test`, `*_debug`). An event's kits (data/kits.yaml `events`: the Shadows Eve pumpkin lairs, the Snowfest trees
  and present lair, the Sunfest and Bunfest kits) are drawn only while `world.live_events` names the event, none by
  default, each Snowfest tree then in its own land's biome. A `world.dungeons` kit whose name gives no biome takes its
  parent folder's (`giantlands`), and an absent `Quantity` means 100 (FACT). With the archive, troved matches each
  captured lair by its cells, when it loads, to the lair, recipe lair or crowd lair of its biome (else of none) one
  of whose pieces it holds at 90 % or more, the piece's best quarter turn and place found by a vote of its cells of
  the lair's rarest colours (data/kits.yaml `cut_lairs`); the lair is then drawn as a variation of that kit's
  design, of its class, and left out or an event's as that kit is, and the log names each match. The kits are the
  work of the game's developers and of the players and builders the archive's CONTRIBUTORS.md credits; troved reads
  them from the owner's folder and never redistributes them.
- It stands only inside its hex's cell, 3 blocks around its pieces included, so no two dungeons meet and each
  stands in its zone. A site on the shore or in the sea, a dungeon reaching the spawn's plateau, or one past the
  world's height holds none.
- Within its pieces' footprints the ground lies flat at its floor, the cell under the root's plug: higher ground
  is cut down to it and lower ground raised. No cave opens there, and no plant, decoration or surface ore grows
  within 3 blocks of the pieces. The pieces' cells take their places over the ground; a carve's cell and a spot
  tag's are air. A colour voxel (21, 24) becomes kind 23 and the kinds every official cell marks get wire bit 29,
  as in the official dungeons, so only a blast breaks a wall and it gives nothing
  ([research/drops.md](research/drops.md) section 1). A kit's dirt and stone stand as hard dirt and hard stone
  (kinds 50 and 51, 500 hardness where theirs is 200, so the block tool cannot break them), as 78 % and 99.3 % of
  those voxels do in the official lairs (OBSERVED); a Shadow Tower room keeps them, the official tower's being
  UNKNOWN. Every cell keeps its voxel's fourth byte in wire bits 24 to 28, its quarter turn turned with its piece; a
  voxel an entity record stands on (a trap, decoration or plant) stands with the record as its block entity, beside
  the plants' in the chunk, but stations, NPCs, signs, portals and LEDs (kinds 5, 7, 61, 76, 77, 94) are left out
  with theirs (the owner's choice), as are the unnamed kinds 66, 72 and 82 until a capture shows them drawn; small
  spikes are hard (value 8) and turrets on.
- The world map's list (`worldmapdungeon`) holds the dungeons within 6 rings of the spawn's hex, each of its class's
  type (FACT: a lair 2, a recipe lair 3, a crowd lair 5, a large dungeon 1): a lair's, a recipe lair's or a crowd
  lair's record at its boss spot, the roster's (its first tag 4, else its first tag 3; OBSERVED, the official record
  stands at the quest chest's cell), a large dungeon's at its root's plug. A boss leaves its class's chest
  (biomes.yaml `props.chests`): a recipe lair's `chest_quest_recipe`, whose loot tags have no rows yet, so it gives
  troved's one gear piece.

With the owner's kits, 170 of the 173 kits that read assemble. With the owner's three folders, all 37 cut lairs of a
biome match a kit (OBSERVED: each the kit it was cut from), 3 of them recipe lairs, 4 Shadows Eve pumpkins and one
the crowd lair, in 7.5 s unoptimised, and the Novice, Adept, Master and Uber 2 worlds of the private test hold 95,
105, 84 and 74 dungeons in those rings, where they held 37, 39 and 40 with `world.dungeons` alone before the rows
(`crates/trove-world/tests/it/dungeons.rs`, gated on `TROVEPS_DUNGEONS`, the archive's and the cut lairs' folders
joined by `TROVEPS_DUNGEON_ARCHIVE` and `TROVEPS_LAIRS`, counts only), holding 6 to 9 M cells at about 25 bytes a
cell; it gives each biome's lairs and large dungeons a hex beside its row's, the lair sites' points refused, by
why, and with every event live each biome's event kits in its draw. A ground keeps its dungeons' cells up to
tuning.yaml's `dungeons.cells_budget` (4 M cells, ours), the least recently read going first and the one being read
always kept. The ground's profile names a digest of the kits, the rows and the tuning, so stored edits sit on the
ground they were made on. A world without kits keeps its ground and its profile as before.

Tests: the assembler's rules (`crates/trove-world/src/dungeons/tests.rs`); a ground with made-up lairs: a flat
floor in their footprints, the column agreeing with a cell read alone, the boss's spot in the room's air over a
carve, nothing growing on it, the same dungeons each time, and a ground without kits unchanged
(`adventure::tests::dungeons_stand_on_a_flat_floor_with_their_cells`); a hex's large dungeon, its recipe lair and
a lair once no recipe design is left, each inside its cell, apart and on its own floor, the lairs alone in Novice,
fewer beside the large dungeon with the gap, and none over steep ground but where the tuning allows it
(`a_hex_holds_its_large_dungeon_and_lair_sites_by_its_biomes_row`); a wall, a kit's stone and dirt, hard, and a
tree's cells as the client is sent them
(`a_dungeon_wall_and_floor_reach_the_client_with_the_no_item_bit_and_a_leaf_does_not`), and a tower room's stone
kept (`a_parts_barricades_turn_to_air_when_its_quest_ends_and_the_other_parts_stand`); a lair's traps
turned and its decoration, with their records beside the plants', and no station
(`a_lair_s_traps_and_decorations_stand_with_their_records_beside_the_plants`); a made-up archive's lairs in their
biomes and an event's kits only while it is live
(`an_archives_lairs_stand_in_their_biomes_and_an_events_kits_only_while_it_is_live`); made-up cut lairs, one holding
an archive kit's two pieces, turned and moved, standing as its variation, one of its pumpkin only at Shadows Eve
(`a_cut_lair_is_drawn_as_a_variation_of_the_kit_it_holds_and_a_cut_pumpkin_waits_for_its_event`); troved's own
lairs from the install standing in a world; in troved, an admin's made-up recipe lair on the map as one at its tag
3, its boss leaving the recipe chest
(`an_admins_recipe_lair_shows_on_the_map_at_its_boss_and_leaves_the_recipe_chest`).

## 10. Cornerstone lots

The plots of an adventure world stand on lots of its ground (`trove_world::adventure::lots`), counted per biome in
the goldens' seven adventure worlds (144 lots, counts only):

- A share of each zone's map columns are lots, the starting zones' or the biome's of data/biomes.yaml: some 9 % in
  the starting zones, 0.9 to 2.4 % in the biomes, none in Sundered Uplands (OBSERVED, each zone's `cornerstones`
  layer). Two lots never share an edge (5 pairs of the 144 do), which spaces the starting zones' lots as the
  goldens do and the biomes' only roughly (INFERRED there; the counts are in `lots`' docs). None lies on the
  spawn's plateau, near a dungeon, on the shore or in the sea.
- A lot is 51 cells of the cornerstone base (kind 6) under its floor (OBSERVED, every lot) and air over it, but for
  the decorations standing beside it that reach over it (OBSERVED in 25 of 81 free lots, 15 of 23 in the
  highlands). Its floor lies at the median of its ground, its base a block under the ground around it (OBSERVED,
  the median over 82 plots). Its plot stands on the edge over the lowest ground outside (OBSERVED: 58 of 79
  plots), and the instance takes the plots with the ground.

The ground's profile names the shares' digest. Tests: `adventure::tests::a_novice_worlds_lots_are_pits_of_the_cornerstone_base_each_with_its_plot`
and, a claim there end to end, `a_plot_of_a_generated_world_takes_a_claim_and_its_lot_comes_back_at_the_pick_up`.

//! Dungeons of real kits (docs/research/w11-dungeons.md), when `TRV_DUNGEONS` names
//! the folder, joined as trvd joins them by the archive's and the cut lairs' when
//! `TRV_DUNGEON_ARCHIVE` and `TRV_LAIRS` name theirs: every kit read and assembled, and
//! adventure worlds of four tiers placing them. Counts only: nothing of the kits is printed or
//! kept. And a made-up dungeon archive's kits, and made-up cut lairs of them.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use libretrv_content::blueprint::{Blueprint, Colour, Voxel, encode};
use libretrv_content::dungeon::{
    Kit, KitError, KitLimits, PLUG, SOCKET, TAG, load_archive, load_kits, load_lairs,
};
use libretrv_world::AdventureGround;
use libretrv_world::adventure::dungeons::{ASSEMBLY_TRIES, MAP_RINGS};
use libretrv_world::data::{Data, KitData};
use libretrv_world::dungeons::{
    FilePieces, KitClass, Kits, OutOfDraw, Spot, assemble, kit_biome, turn,
};
use libretrv_world::worlds::{Biome, TierWorld, ZoneLevel, ZoneRole};
use libretrv_world::zones::Hex;

#[test]
fn private_dungeon_kits_assemble_and_stand_in_the_worlds() {
    let Ok(dir) = std::env::var("TRV_DUNGEONS") else {
        return;
    };
    let started = Instant::now();
    let (dungeons, failed) = load_kits(std::path::Path::new(&dir), &KitLimits::DEFAULT).unwrap();
    let assembled = dungeons
        .iter()
        .filter(|kit| assemble(kit, 1).is_some())
        .count();
    let placed = dungeons
        .iter()
        .filter(|kit| kit_biome(&kit.name).is_some())
        .count();
    println!(
        "kits {} (unreadable {}), assembled {assembled}, with a biome {placed}, in {:?}",
        dungeons.len(),
        failed.len(),
        started.elapsed()
    );
    assert!(assembled * 10 >= dungeons.len() * 9, "most kits assemble");
    let files = || Arc::new(FilePieces::new(KitLimits::DEFAULT));
    let archive = std::env::var("TRV_DUNGEON_ARCHIVE").ok().map(|root| {
        let kinds = &KitData::builtin().kinds;
        let (archive, failed) = load_archive(Path::new(&root), kinds, &KitLimits::DEFAULT).unwrap();
        println!(
            "archive kits {} (unreadable {})",
            archive.len(),
            failed.len()
        );
        archive
    });
    let lairs = std::env::var("TRV_LAIRS").ok().map(|folder| {
        let (lairs, failed) = load_lairs(Path::new(&folder), &KitLimits::DEFAULT).unwrap();
        println!("cut lairs {} (unreadable {})", lairs.len(), failed.len());
        lairs
    });
    // The kits joined as trvd joins them, `live` the events on, the cut lairs linked to the kits
    // they were cut from where the archive is read.
    let joined = |live: &[String]| {
        let mut kits = Kits::new(dungeons.clone(), files(), live);
        if let Some(archive) = &archive {
            kits = kits.join(Kits::archive(archive.clone(), files(), live));
        }
        if let Some(lairs) = &lairs {
            let mut lairs = Kits::lairs(lairs.clone(), files(), live);
            if archive.is_some() {
                let started = Instant::now();
                let links;
                (lairs, links) = lairs.linked(&kits, live);
                let linked = links.iter().filter(|link| link.kit.is_some()).count();
                let gave_up = links.iter().filter(|link| link.gave_up).count();
                let mut by_class: BTreeMap<KitClass, usize> = BTreeMap::new();
                for (_, draw) in lairs.draws() {
                    *by_class.entry(draw.class).or_default() += 1;
                }
                let out = lairs.draws().filter(|(_, draw)| draw.out.is_some()).count();
                println!(
                    "cut lairs linked {linked} of {} ({gave_up} gave up) in {:?}; by class {by_class:?}, {out} out of the draw",
                    links.len(),
                    started.elapsed()
                );
            }
            kits = kits.join(lairs);
        }
        kits
    };
    let kits = joined(&[]);
    // Per biome, the kits of its draw by class (those of an event alone where `events`), and how
    // many of them assemble.
    let data = KitData::builtin();
    let classes = [KitClass::Large, KitClass::Lair, KitClass::Recipe];
    let counts = |kits: &Kits, biome, events: bool| {
        classes.map(|class| {
            let event = |kit: &&Arc<Kit>| !events || data.event_of(&kit.name).is_some();
            let drawn: Vec<_> = kits.in_draw(biome, class).filter(event).collect();
            let fits =
                |kit: &&&Arc<Kit>| (0..ASSEMBLY_TRIES).any(|seed| assemble(kit, seed).is_some());
            (drawn.len(), drawn.iter().filter(fits).count())
        })
    };
    for biome in Biome::ALL {
        let counts = counts(&kits, biome, false);
        if counts.iter().any(|&(drawn, _)| drawn > 0) {
            println!("{biome}: drawn (and assembling) large, lairs, recipe lairs {counts:?}");
        }
    }
    // With every event live, the events' kits in their biomes' draws.
    let live = joined(&data.events.keys().cloned().collect::<Vec<_>>());
    for biome in Biome::ALL {
        let counts = counts(&live, biome, true);
        if counts.iter().any(|&(drawn, _)| drawn > 0) {
            println!("{biome}: every event live, its event kits drawn (and assembling) {counts:?}");
        }
    }
    let class_of: BTreeMap<&str, KitClass> = kits
        .draws()
        .map(|(kit, draw)| (kit.name.as_str(), draw.class))
        .collect();
    for (tier, seed) in [(0, 101), (1, 42), (3, 7), (5, 7)] {
        let world = TierWorld::new(ZoneLevel::new(tier).unwrap(), seed);
        let ground = AdventureGround::new(world, crate::worlds::template())
            .unwrap()
            .with_dungeons(kits.clone());
        let started = Instant::now();
        let mapped = ground.mapped_dungeons();
        let spent = started.elapsed();
        // A boss at its first tag 4, else its first tag 3, as its roster takes it.
        let boss = |spot: &Spot| matches!(spot, Spot::Boss | Spot::Quest);
        let bosses = mapped
            .iter()
            .filter(|(_, d)| d.spots().iter().any(|(spot, _)| boss(spot)))
            .count();
        // The columns of the first dungeon, read whole.
        let started = Instant::now();
        let mut columns = 0;
        if let Some((_, dungeon)) = mapped.first() {
            let ([x0, z0], [x1, z1]) = dungeon.extent();
            for x in (x0.div_euclid(16)..=x1.div_euclid(16)).map(|c| c * 16) {
                for z in (z0.div_euclid(16)..=z1.div_euclid(16)).map(|c| c * 16) {
                    ground.column([x, z]).unwrap();
                    columns += 1;
                }
            }
        }
        // The map's dungeons' cells: what a ground keeping them all would hold (it keeps the
        // tuning's `cells_budget` at most).
        let (mut cells, mut bytes) = (0, 0);
        for (_, dungeon) in &mapped {
            let held = dungeon.cells(kits.source().as_ref(), true).unwrap();
            (cells, bytes) = (cells + held.len(), bytes + held.bytes());
        }
        let mut records: BTreeMap<KitClass, usize> = BTreeMap::new();
        for (_, dungeon) in &mapped {
            *records
                .entry(class_of[dungeon.kit.name.as_str()])
                .or_default() += 1;
        }
        println!(
            "tier {tier}: {} dungeons on the map ({bosses} with a boss, {records:?}) placed in {spent:?}; {columns} columns of one in {:?}; their cells {cells} in {} MB, {} bytes a cell",
            mapped.len(),
            started.elapsed(),
            bytes >> 20,
            bytes / cells.max(1)
        );
        assert!(!mapped.is_empty());
        // Per biome, the mean of lairs and large dungeons a hex against its row's, and the lair
        // sites' points refused, by why.
        let mut biomes: BTreeMap<Biome, (u32, u32, u32, BTreeMap<_, usize>)> = BTreeMap::new();
        for hex in (2..=MAP_RINGS).flat_map(|ring| Hex::ORIGIN.ring(ring)) {
            let zone = &ground.recipe().zones[ground.layout().zone_of(hex).unwrap()];
            if zone.role != ZoneRole::Biome {
                continue;
            }
            let (hexes, lairs, large, refused) = biomes.entry(zone.biome).or_default();
            *hexes += 1;
            for dungeon in ground.dungeons_of(hex).iter() {
                match class_of[dungeon.kit.name.as_str()] {
                    KitClass::Large => *large += 1,
                    _ => *lairs += 1,
                }
            }
            for (why, count) in ground.refusals_of(hex) {
                *refused.entry(why).or_default() += count;
            }
        }
        for (biome, (hexes, lairs, large, refused)) in biomes {
            let row = Data::builtin().dungeon_row(biome);
            let weights: f64 = row.lairs.iter().sum();
            let mean = row
                .lairs
                .iter()
                .enumerate()
                .map(|(k, w)| k as f64 * w)
                .sum::<f64>();
            let ranked = world.tier >= row.from_tier;
            let row_large = if ranked { row.large } else { 0.0 };
            let a_hex = |n: u32| f64::from(n) / f64::from(hexes);
            println!(
                "  {biome}: {hexes} hexes, lairs {:.2} a hex (row {:.2}), large {:.2} (row {row_large:.2}), refused {refused:?}",
                a_hex(lairs),
                mean / weights,
                a_hex(large)
            );
        }
    }
}

/// A starting zone takes its outpost's pad, as the official worlds' starting zones name theirs
/// (OBSERVED): the Highlands' at Novice, the Cursed Vale's at Elite, Neon City's at Uber 3, the
/// Sundered Uplands' from Uber 7; trvd's own recipes' starting zones their tier's.
#[test]
fn a_starting_zone_takes_its_outposts_pad() {
    use libretrv_world::worlds::ZoneLevel;
    use libretrv_world::worlds::official::AdventureWorlds;
    let data = &KitData::builtin().spawn_shrines;
    let pad = |tier| {
        let outpost = AdventureWorlds::builtin().outpost(ZoneLevel::new(tier).unwrap());
        data.pad_of(outpost.unwrap()).to_owned()
    };
    assert_eq!(pad(0), "shrine/highlands/spawn_pad_01");
    assert_eq!(pad(2), "shrine/death/spawn_pad_01");
    assert_eq!(pad(6), "shrine/neoncity/spawn_pad_01");
    assert_eq!(pad(15), "shrine/giantlands/spawn_pad_01");
}

/// The archive's spawn pads, when `TRV_DUNGEON_ARCHIVE` names its `poi` folder: every pad
/// data/kits.yaml names reads, and the Highlands pad places its adventure giver, its stations and
/// its tutorial NPCs, not its sign record; the tutorial's start village its NPCs and stations.
#[test]
fn private_spawn_pads_read_with_their_objects() {
    use libretrv_world::adventure::shrines::ShrinePads;
    let Ok(root) = std::env::var("TRV_DUNGEON_ARCHIVE") else {
        return;
    };
    let data = &KitData::builtin().spawn_shrines;
    let (pads, failed) = ShrinePads::load(Path::new(&root), data, &KitLimits::DEFAULT);
    assert!(failed.is_empty(), "{failed:?}");
    assert_eq!(pads.len(), data.named().count());
    let kit = pads.kit("shrine/highlands/spawn_pad_01").unwrap();
    let cells = pads.source().cells(&kit.pieces[0].shape).unwrap();
    let placed: BTreeSet<&str> = (cells.objects.iter())
        .map(|object| object.prefab.as_str())
        .filter(|prefab| !data.leaves_out(prefab))
        .collect();
    let wanted = [
        "npc/outpost/highlands_adventure",
        "npc/outpost/adventurine_merchant",
        "placeable/crafting/deconstructor_interactive",
        "placeable/armorforge_interactive",
        "placeable/chest_personal_basic_interactive",
        "placeable/refiller_healthflask_interactive",
        "npc/tutorial/highlands_qubesly_scriptable_01",
        "placeable/crafting/donation/trove_interactive",
    ];
    for prefab in wanted {
        assert!(placed.contains(prefab), "{prefab}");
    }
    assert!(!placed.contains("sign_tutorial_tip"));

    // The tutorial's start village places the tutorial's NPCs and stations (OBSERVED, the
    // new-account capture's village, tutorial.md 1.3).
    let kit = pads.kit("tutorial/e_g_start_adventure_tutorial").unwrap();
    let cells = pads.source().cells(&kit.pieces[0].shape).unwrap();
    let placed: BTreeSet<&str> = (cells.objects.iter())
        .map(|object| object.prefab.as_str())
        .filter(|prefab| !data.leaves_out(prefab))
        .collect();
    let wanted = [
        "npc/tutorial/startingzone_qubesly_scriptable_01",
        "npc/tutorial/startingzone_qubesly_scriptable_02",
        "npc/tutorial/startingzone_sebastian",
        "placeable/crafting/tutorial_startingzone_feedtrough_interactive",
        "placeable/crafting/tutorial_startingzone_horseshoes_interactive",
        "placeable/classchanger_interactive",
        "placeable/portal/hub_tutorial_interactive",
        "placeable/barbershop_interactive",
        "placeable/crafting/home_novice_interactive",
        "placeable/sign/static/howto_adv_world_big_interactive",
    ];
    for prefab in wanted {
        assert!(placed.contains(prefab), "{prefab}");
    }
}

/// The tutorial world with the archive's pads (`TRV_DUNGEON_ARCHIVE`) stands every target its
/// golden-thread steps name in it (OBSERVED, na tutorial.md 1.3): the start village's NPCs and
/// stations, Sebastian in the peaceful zone, and 3 highlands outposts, each the Highlands pad's
/// Qubesly ("Find Qubesly in the Medieval Highlands"), adventure giver, Rally Blade and
/// deconstructor, over several seeds.
#[test]
fn private_the_tutorial_world_stands_its_steps_targets() {
    use libretrv_world::adventure::shrines::ShrinePads;
    let Ok(root) = std::env::var("TRV_DUNGEON_ARCHIVE") else {
        return;
    };
    let data = &KitData::builtin().spawn_shrines;
    let (pads, failed) = ShrinePads::load(Path::new(&root), data, &KitLimits::DEFAULT);
    assert!(failed.is_empty(), "{failed:?}");
    for seed in [1, 7, 1_795_000_000] {
        let ground = AdventureGround::new(TierWorld::tutorial(seed), crate::worlds::template());
        let ground = ground.unwrap().with_shrines(&pads);
        let count = |prefab: &str| {
            let objects = ground.shrine_objects().iter();
            objects.filter(|object| object.path == prefab).count()
        };
        let outposts = (ground.shrines().iter())
            .filter(|shrine| shrine.pad == "shrine/highlands/spawn_pad_01")
            .count();
        assert_eq!(outposts, 3, "seed {seed}");
        for (prefab, least) in [
            ("npc/tutorial/highlands_qubesly_scriptable_01", 3),
            ("npc/outpost/highlands_adventure", 3),
            ("placeable/friendstone_interactive", 3),
            ("placeable/crafting/deconstructor_interactive", 3),
            ("npc/tutorial/startingzone_qubesly_scriptable_01", 1),
            (
                "placeable/crafting/tutorial_startingzone_feedtrough_interactive",
                1,
            ),
            ("placeable/crafting/home_novice_interactive", 1),
            ("placeable/barbershop_interactive", 1),
            ("npc/tutorial/peaceful_sebastian", 1),
        ] {
            assert!(
                count(prefab) >= least,
                "seed {seed}: {prefab} {}",
                count(prefab)
            );
        }
    }
}

/// The portals of every kit of the dungeons, the archive and the cut lairs, when `TRV_DUNGEONS`,
/// `TRV_DUNGEON_ARCHIVE` and `TRV_LAIRS` name them, over 8 layouts a kit (libretrv_world::dungeon_runs::PortalPlan): a
/// layout of 2 or more teleporter spots stands one teleporter on each, its quest portals one on
/// each completion and outside spot; each ring is one cycle over all of its portals, each
/// leading to another's place, never its own (a lone quest portal its own), no two on one cell.
/// Counts only.
#[test]
fn private_kits_portals_ring_and_each_lands_on_its_partner() {
    use libretrv_world::dungeon_runs::{Portal, PortalPlan, Prop};
    use libretrv_world::dungeons::PlacedDungeon;
    let mut kits: Vec<Arc<Kit>> = Vec::new();
    if let Ok(dir) = std::env::var("TRV_DUNGEONS") {
        let (dungeons, _) = load_kits(Path::new(&dir), &KitLimits::DEFAULT).unwrap();
        kits.extend(dungeons.into_iter().map(Arc::new));
    }
    if let Ok(root) = std::env::var("TRV_DUNGEON_ARCHIVE") {
        let kinds = &KitData::builtin().kinds;
        let (archive, _) = load_archive(Path::new(&root), kinds, &KitLimits::DEFAULT).unwrap();
        kits.extend(archive.into_iter().map(Arc::new));
    }
    if let Ok(folder) = std::env::var("TRV_LAIRS") {
        let (lairs, _) = load_lairs(Path::new(&folder), &KitLimits::DEFAULT).unwrap();
        kits.extend(lairs.into_iter().map(Arc::new));
    }
    if kits.is_empty() {
        return;
    }
    // Following `ring` from its first portal: the places met before coming back.
    let cycle = |ring: &[Portal]| {
        let mut met: Vec<[f32; 3]> = ring.iter().take(1).map(|portal| portal.at).collect();
        while let Some(next) = ring.iter().find(|portal| Some(&portal.at) == met.last()) {
            if next.to == met[0] || met.len() > ring.len() {
                break;
            }
            met.push(next.to);
        }
        met.len()
    };
    let (mut layouts, mut teleporters, mut quest) = (0, 0, 0);
    for kit in &kits {
        for seed in 0..8 {
            let Some(layout) = assemble(kit, seed) else {
                continue;
            };
            layouts += 1;
            let dungeon = PlacedDungeon::new(Arc::clone(kit), layout, [0, 64, 0]);
            let spots = dungeon.spots();
            let count = |wanted| spots.iter().filter(|(spot, _)| *spot == wanted).count();
            let plan = PortalPlan::official(&dungeon);
            let ends = count(Spot::Teleporter);
            let label = format!("{} seed {seed}", kit.name);
            assert_eq!(
                plan.teleporters.len(),
                if ends < 2 { 0 } else { ends },
                "{label}"
            );
            let (done, out) = (count(Spot::Completion), count(Spot::Exit));
            assert_eq!(plan.quest.len(), done + out, "{label}");
            let props = plan.quest.iter().map(|portal| portal.prop);
            let wanted = [(Prop::Completion, done), (Prop::Outside, out)];
            let wanted = wanted
                .into_iter()
                .flat_map(|(prop, n)| std::iter::repeat_n(prop, n));
            assert!(props.eq(wanted), "{label}");
            for ring in [&plan.teleporters, &plan.quest] {
                assert_eq!(cycle(ring), ring.len(), "{label}");
                let cells: BTreeSet<[i64; 3]> = ring
                    .iter()
                    .map(|p| p.at.map(|v| v.floor() as i64))
                    .collect();
                assert_eq!(cells.len(), ring.len(), "{label}: two on a cell");
                for portal in ring.iter() {
                    assert!(ring.iter().any(|other| other.at == portal.to), "{label}");
                    assert!(ring.len() == 1 || portal.to != portal.at, "{label}");
                }
            }
            (teleporters, quest) = (
                teleporters + plan.teleporters.len(),
                quest + plan.quest.len(),
            );
        }
    }
    println!(
        "{} kits, {layouts} layouts: {teleporters} teleporters, {quest} quest portals",
        kits.len()
    );
    assert!(layouts > 0);
}

/// trvd's own lairs from the install, when `TRV_INSTALL` names one: both read, assemble and
/// stand in a world's biomes.
#[test]
fn trvds_own_lairs_stand_in_a_world() {
    let Some(root) = crate::common::install_root() else {
        return;
    };
    let install = libretrv_content::Install::open(&root).unwrap();
    let kits = libretrv_world::dungeons::own_lairs(&install);
    assert_eq!(kits.list().len(), libretrv_world::dungeons::OWN_LAIRS.len());
    for kit in kits.list() {
        assert!(assemble(kit, 1).is_some(), "{}", kit.name);
    }
    let world = TierWorld::new(ZoneLevel::new(1).unwrap(), 42);
    let ground = AdventureGround::new(world, crate::worlds::template())
        .unwrap()
        .with_dungeons(kits);
    let mapped = ground.mapped_dungeons();
    assert!(mapped.len() >= 10, "{}", mapped.len());
    for (_, dungeon) in mapped.iter().take(3) {
        let spots = dungeon.spots();
        let (_, boss) = spots.iter().find(|(spot, _)| *spot == Spot::Boss).unwrap();
        // The boss stands on the ground in front of the lair, in the air over the floor.
        assert_eq!(boss[1], dungeon.floor() + 1);
        assert_eq!(ground.cell(boss[0], boss[1], boss[2]).kind, 0);
        assert!(ground.solid(boss[0], boss[1] - 1, boss[2]));
    }
}

/// A piece of a made-up kit: a floor of blue `floor` under its plug and a boss's tag above it.
fn piece(floor: u8) -> Vec<u8> {
    let floor = u32::from(floor);
    let floor = (-2..=2).flat_map(|x| (-2..=2).map(move |z| voxel([x, -1, z], 21, floor)));
    let joints = [voxel([0, 0, 0], PLUG, 0), voxel([0, 1, 0], TAG, 3)];
    encode(&Blueprint::from_voxels(floor.chain(joints), Vec::new())).unwrap()
}

/// A made-up lair kit in `folder` under `root`, its manifest `manifest.dungeon` naming `pieces`,
/// each the room of [`piece`] with a floor of blue 0x30.
fn kit(root: &Path, folder: &Path, manifest: &str, pieces: &str) {
    let dir = root.join(folder);
    std::fs::create_dir_all(&dir).unwrap();
    lair_manifest(&dir, manifest, &pieces.split(' ').collect::<Vec<_>>());
    std::fs::write(dir.join("room.blueprint"), piece(0x30)).unwrap();
}

/// Writes the manifest `{name}.dungeon` of a made-up lair in `dir`, naming `pieces`.
fn lair_manifest(dir: &Path, name: &str, pieces: &[&str]) {
    let sections = pieces.iter().map(|p| format!("[{p}]\nBlueprint = {p}\n"));
    let text = format!("[Dungeon]\nType = Lair\n{}", sections.collect::<String>());
    std::fs::write(dir.join(format!("{name}.dungeon")), text).unwrap();
}

/// A made-up dungeon archive under `root`: a kit of each of its forms and fates, a folder whose
/// name is not UTF-8, a `geode` kit, and the kits `more`, each a folder and its manifest's name.
fn made_up_archive(root: &Path, more: &[(&str, &str)]) {
    use std::os::unix::ffi::OsStrExt;
    let kits = [
        ("lair/candy/cookie", "cookie"),
        ("lair/highlands", "tomb"),
        ("lair/highlands/keep", "keep"),
        ("lair/luminopolis/combat/blimp", "blimp"),
        ("shrine/fae/recipe", "recipe"),
        ("shrine/unity", "unity_shrine"),
        ("lair/test/hideout", "hideout"),
        ("geode/x", "x"),
    ];
    for (folder, manifest) in kits.iter().chain(more) {
        kit(root, Path::new(folder), manifest, "room");
    }
    kit(root, Path::new("lair/undead/crypt"), "crypt", "room gone");
    std::fs::create_dir_all(root.join("lair/candy/cookie/notes")).unwrap();
    let not_utf8 = Path::new("lair/candy").join(std::ffi::OsStr::from_bytes(b"lollipop\xff"));
    kit(root, &not_utf8, "lollipop", "room");
}

#[test]
fn an_archives_kits_load_by_path_into_their_draws_and_an_admin_places_one() {
    let root = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    made_up_archive(root.path(), &[]);
    let kinds = &KitData::builtin().kinds;
    let (kits, failed) = load_archive(root.path(), kinds, &KitLimits::DEFAULT).unwrap();
    assert!(matches!(failed[..], [(_, KitError::Name(_))]), "{failed:?}");
    let kits = Kits::archive(kits, Arc::new(FilePieces::new(KitLimits::DEFAULT)), &[]);
    let draws: Vec<String> = kits
        .draws()
        .map(|(kit, draw)| {
            format!(
                "{} {:?} {:?} {:?}",
                kit.name, draw.biomes, draw.class, draw.out
            )
        })
        .collect();
    assert_eq!(
        draws,
        [
            "lair/candy/cookie [Candy] Lair None",
            "lair/highlands/keep [Highlands] Lair None",
            "lair/highlands/tomb [Highlands] Lair None",
            "lair/luminopolis/combat/blimp [NeonCity] Lair None",
            "lair/test/hideout [] Lair Some(NoBiome)",
            "lair/undead/crypt [Undead] Lair Some(PieceMissing)",
            "shrine/fae/recipe [Fae] Recipe None",
            "shrine/unity [] Crowd Some(NoBiome)",
        ]
    );
    // Joined after world.dungeons' nest, in Giantlands by its folder: where its room is the same,
    // each archive kit that would be drawn is a copy; where its room's floor has another colour,
    // none is.
    let copies = |floor: u8| {
        let folder = format!("dungeons{floor}");
        kit(
            root.path(),
            &Path::new(&folder).join("giantlands/nest"),
            "nest",
            "room",
        );
        let folder = root.path().join(folder);
        std::fs::write(folder.join("giantlands/nest/room.blueprint"), piece(floor)).unwrap();
        let (earlier, _) = load_kits(&folder, &KitLimits::DEFAULT).unwrap();
        let earlier = Kits::new(earlier, Arc::new(FilePieces::new(KitLimits::DEFAULT)), &[]);
        let joined = earlier.join(kits.clone());
        let drawn: Vec<String> = joined
            .in_biome(Biome::Giantlands)
            .map(|kit| kit.name.clone())
            .collect();
        let copy = Some(OutOfDraw::Copy);
        let copies = joined.draws().filter(|(_, draw)| draw.out == copy).count();
        (drawn, copies)
    };
    let nest = vec!["nest".to_owned()];
    assert_eq!(copies(0x30), (nest.clone(), 5));
    assert_eq!(copies(0x31), (nest, 0));
    // An admin places one by name, and no other.
    let world = TierWorld::new(ZoneLevel::new(1).unwrap(), 42);
    let ground = AdventureGround::new(world, crate::worlds::template())
        .unwrap()
        .with_dungeons(kits);
    let place = |name: &str| {
        let mut hexes = (2..=4).flat_map(|ring| Hex::ORIGIN.ring(ring));
        hexes.find_map(|hex| {
            let placed = ground.clone().with_placed([(hex, name.to_owned())]);
            placed.dungeons_of(hex).first().cloned()
        })
    };
    let cookie = place("lair/candy/cookie").expect("the cookie lair stands");
    assert_eq!(cookie.kit.name, "lair/candy/cookie");
    assert!(place("geode/x").is_none());
}

#[test]
fn an_archives_lairs_stand_in_their_biomes_and_an_events_kits_only_while_it_is_live() {
    let root = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let more = [
        ("lair/frontier/shadowseve_pumpkin", "pumpkin"),
        ("lair/candy/cakecandle", "cakecandle"),
    ];
    made_up_archive(root.path(), &more);
    // world.dungeons' Snowfest tree of Candy, its room's floor of another blue than the archive's,
    // so that no archive kit is a copy of it.
    let tree = Path::new("dungeons/snowfest_tree_candy");
    kit(root.path(), tree, "snowfest_tree_candy", "room");
    std::fs::write(root.path().join(tree).join("room.blueprint"), piece(0x31)).unwrap();
    // Each biome and kit standing in the map's rings of an Uber 2 world, which holds Candy,
    // Highlands and Frontier, the events `live` on.
    let stands = |live: &[String]| {
        let files = || Arc::new(FilePieces::new(KitLimits::DEFAULT));
        let limits = &KitLimits::DEFAULT;
        let (dungeons, _) = load_kits(&root.path().join("dungeons"), limits).unwrap();
        let kinds = &KitData::builtin().kinds;
        let (archive, _) = load_archive(root.path(), kinds, limits).unwrap();
        let kits = Kits::new(dungeons, files(), live).join(Kits::archive(archive, files(), live));
        let world = TierWorld::new(ZoneLevel::new(5).unwrap(), 42);
        let ground = AdventureGround::new(world, crate::worlds::template())
            .unwrap()
            .with_dungeons(kits);
        let biome = |hex| ground.recipe().zones[ground.layout().zone_of(hex).unwrap()].biome;
        let mapped = ground.mapped_dungeons().into_iter();
        let stands = mapped.map(|(hex, dungeon)| (biome(hex), dungeon.kit.name.clone()));
        stands.collect::<BTreeSet<_>>()
    };
    type Stands = BTreeSet<(Biome, String)>;
    let has = |stands: &Stands, biome, name: &str| stands.contains(&(biome, name.to_owned()));
    let off = stands(&[]);
    assert!(has(&off, Biome::Candy, "lair/candy/cookie"), "{off:?}");
    assert!(has(&off, Biome::Highlands, "lair/highlands/tomb"));
    let never = [
        "shrine/unity",
        "lair/test/hideout",
        "lair/undead/crypt",
        "lair/candy/cakecandle",
        "lair/frontier/shadowseve_pumpkin",
        "snowfest_tree_candy",
    ];
    assert!(off.iter().all(|(_, name)| !never.contains(&name.as_str())));
    let on = stands(&["snowfest".to_owned(), "shadowseve".to_owned()]);
    assert!(has(&on, Biome::Candy, "snowfest_tree_candy"), "{on:?}");
    assert!(has(
        &on,
        Biome::Frontier,
        "lair/frontier/shadowseve_pumpkin"
    ));
}

/// A voxel of `block_type` and colour `rgb` at `pos`.
fn voxel(pos: [i32; 3], block_type: u16, rgb: u32) -> Voxel {
    let [_, r, g, b] = rgb.to_be_bytes();
    let colour = Colour { r, g, b };
    let flags = 0;
    Voxel {
        pos,
        block_type,
        colour,
        flags,
    }
}

/// A made-up block of cells from `low` to `high`, each of a colour of its own by `seed`: stone
/// (3) on its lowest layer, colour blocks (21) above.
fn block(seed: u32, low: [i32; 3], high: [i32; 3]) -> Vec<Voxel> {
    let mut voxels = Vec::new();
    for x in low[0]..=high[0] {
        for y in low[1]..=high[1] {
            for z in low[2]..=high[2] {
                let [a, b, c] = [x, y, z].map(|v| v as u32);
                let hash = (a.wrapping_mul(73_856_093) ^ b.wrapping_mul(19_349_663))
                    ^ c.wrapping_mul(83_492_791)
                    ^ seed.wrapping_mul(2_654_435_761);
                let kind = if y == low[1] { 3 } else { 21 };
                voxels.push(voxel([x, y, z], kind, hash.wrapping_mul(0x9E37_79B1) >> 8));
            }
        }
    }
    voxels
}

/// Writes `voxels` as the blueprint `path`.
fn blueprint(path: &Path, voxels: Vec<Voxel>) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let bytes = encode(&Blueprint::from_voxels(voxels, Vec::new())).unwrap();
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn a_cut_lair_is_drawn_as_a_variation_of_the_kit_it_holds_and_a_cut_pumpkin_waits_for_its_event() {
    let root = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let (poi, cut) = (root.path().join("poi"), root.path().join("lairs"));
    let (plug, boss) = (voxel([0, 0, 0], PLUG, 0), voxel([0, 0, 2], TAG, 3));
    let room = |cells: &[Voxel]| [cells, &[plug, boss]].concat();
    // The archive's keep, a hall on its plug with its tower on the hall's socket, and its pumpkin.
    let (hall, tower) = (
        block(1, [-4, -3, -4], [4, -1, 4]),
        block(2, [1, -3, -2], [6, 3, 2]),
    );
    let pumpkin = block(3, [-5, -2, -5], [5, -1, 5]);
    let keep = poi.join("lair/highlands/keep");
    let joints = [plug, voxel([5, 0, 0], SOCKET, 1), boss];
    blueprint(&keep.join("hall.blueprint"), [&hall[..], &joints].concat());
    let tower_plug = voxel([0, 0, 0], PLUG, 1);
    blueprint(
        &keep.join("tower.blueprint"),
        [&tower[..], &[tower_plug]].concat(),
    );
    lair_manifest(&keep, "keep", &["hall", "tower"]);
    let pumpkins = poi.join("lair/highlands/shadowseve_pumpkin");
    blueprint(&pumpkins.join("room.blueprint"), room(&pumpkin));
    lair_manifest(&pumpkins, "shadowseve_pumpkin", &["room"]);
    // A cut of the keep, turned once and moved, its stone written hard, a few cells of other
    // colours and ground about it; a cut of the pumpkin; and one of no archive kit.
    let cut_at = |[x, y, z]: [i32; 3]| {
        let [x, y, z] = turn([x, y, z], 1);
        [x + 7, y + 2, z - 3]
    };
    let moved = tower.iter().map(|v| Voxel {
        pos: [v.pos[0] + 5, v.pos[1], v.pos[2]],
        ..*v
    });
    let mut keep_cut: Vec<Voxel> = hall.iter().copied().chain(moved).collect();
    for (n, v) in keep_cut.iter_mut().enumerate() {
        v.pos = cut_at(v.pos);
        v.block_type = if v.block_type == 3 { 51 } else { v.block_type };
        v.colour.g ^= if n % 40 == 0 { 0x55 } else { 0 };
    }
    let ground = (0..=14).flat_map(|x| (-17..=4).map(move |z| voxel([x, -2, z], 1, 0x80_6040)));
    let joints = [
        voxel(cut_at([0, 0, 0]), PLUG, 0),
        voxel(cut_at([0, 0, 2]), TAG, 3),
    ];
    keep_cut.extend(ground.chain(joints));
    blueprint(&cut.join("highlands_91_a.blueprint"), keep_cut);
    blueprint(&cut.join("highlands_92_a.blueprint"), room(&pumpkin));
    let other = block(4, [-4, -2, -4], [4, -1, 4]);
    blueprint(&cut.join("highlands_93_a.blueprint"), room(&other));
    // Two designs stand with no event live: the keep, of two variations, and highlands_93.
    let designs = ["highlands_91_a", "highlands_93_a", "lair/highlands/keep"];
    // The Highlands dungeons of each hex within 12 rings of a Novice world, whose four biomes leave
    // Highlands many, the kits joined as trvd joins them, the events `live` on.
    let stands = |live: &[String]| {
        let files = || Arc::new(FilePieces::new(KitLimits::DEFAULT));
        let (limits, kinds) = (&KitLimits::DEFAULT, &KitData::builtin().kinds);
        let kits = Kits::archive(load_archive(&poi, kinds, limits).unwrap().0, files(), live);
        let lairs = Kits::lairs(load_lairs(&cut, limits).unwrap().0, files(), live);
        let kits = kits.clone().join(lairs.linked(&kits, live).0);
        let world = TierWorld::new(ZoneLevel::new(0).unwrap(), 42);
        let ground = AdventureGround::new(world, crate::worlds::template())
            .unwrap()
            .with_dungeons(kits);
        let highlands = |hex: &Hex| {
            let zone = ground.layout().zone_of(*hex).unwrap();
            ground.recipe().zones[zone].biome == Biome::Highlands
        };
        let hexes = (2..=12)
            .flat_map(|ring| Hex::ORIGIN.ring(ring))
            .filter(highlands);
        let names = |hex| {
            let dungeons = ground.dungeons_of(hex);
            // The keep stands as its two pieces, its tower on its hall's socket.
            let mut keeps = dungeons.iter().filter(|d| d.kit.name == designs[2]);
            assert!(keeps.all(|keep| keep.layout.placed.len() == 2));
            dungeons.iter().map(|d| d.kit.name.clone()).collect()
        };
        hexes.map(names).collect::<Vec<BTreeSet<String>>>()
    };
    // The keep's two variations never stand in one hex.
    let off = stands(&[]);
    let stood: BTreeSet<&str> = off.iter().flatten().map(String::as_str).collect();
    assert_eq!(stood, designs.into(), "{off:?}");
    let both = |hex: &BTreeSet<String>| hex.contains(designs[0]) && hex.contains(designs[2]);
    assert!(off.iter().any(|hex| hex.len() >= 2), "{off:?}");
    assert!(!off.iter().any(both), "{off:?}");
    let on = stands(&["shadowseve".to_owned()]);
    assert!(
        on.iter().flatten().any(|name| name == "highlands_92_a"),
        "{on:?}"
    );
}

/// Every overworld kit of the dungeons and the archive, when `TRV_DUNGEONS` and
/// `TRV_DUNGEON_ARCHIVE` name them, every event live, over 2 layouts a kit
/// (libretrv_world::dungeon_runs::PortalPlan::of): a quest portal in its boss's room takes a
/// player out, and a sealed boss room has a teleporter that leads into it; no boss lies buried in
/// its blocks. The Shadow Colosseum stands no portal, as the official (OWNER 2026-12-15): its arena
/// opens to the air.
#[test]
fn private_kits_every_boss_leaves_an_exit_and_every_sealed_room_a_way_in() {
    use libretrv_world::dungeon_reach::DungeonReach;
    use libretrv_world::dungeon_runs::PortalPlan;
    use libretrv_world::dungeons::PlacedDungeon;
    let colosseum = &libretrv_world::worlds::adventure2::colosseum().unwrap().kit;
    let files = Arc::new(FilePieces::new(KitLimits::DEFAULT));
    let data = KitData::builtin();
    let live: Vec<String> = data.events.keys().cloned().collect();
    let mut kits = Kits::none();
    if let Ok(dir) = std::env::var("TRV_DUNGEONS") {
        let (dungeons, _) = load_kits(Path::new(&dir), &KitLimits::DEFAULT).unwrap();
        kits = Kits::new(dungeons, files.clone(), &live);
    }
    if let Ok(root) = std::env::var("TRV_DUNGEON_ARCHIVE") {
        let (archive, _) =
            load_archive(Path::new(&root), &data.kinds, &KitLimits::DEFAULT).unwrap();
        kits = kits.join(Kits::archive(archive, files.clone(), &live));
    }
    let (mut layouts, mut failed) = (0, Vec::new());
    for (kit, draw) in kits.draws() {
        if draw.out.is_some() {
            continue;
        }
        for seed in 0..2 {
            let Some(layout) = assemble(kit, seed) else {
                continue;
            };
            // Its floor at 63, or as low as its lowest cell, at 4, lets it (AdventureGround::fits).
            let low = layout.bounds(kit).0[1];
            let origin = [0, 64.max(4 - low), 0];
            let placed = PlacedDungeon::new(Arc::clone(kit), layout, origin).with_class(draw.class);
            let cells = placed.cells(files.as_ref(), true).unwrap();
            let plan = PortalPlan::of(&placed, &cells);
            let reach = DungeonReach::of(&placed, &cells);
            if reach.boss().is_none() {
                continue;
            }
            layouts += 1;
            if reach.buried() {
                failed.push(format!("{} seed {seed}: its boss buried", kit.name));
                continue;
            }
            if kit.name == *colosseum {
                if reach.sealed() != Some(false) || !plan.quest.is_empty() {
                    failed.push(format!("{} seed {seed}: closed or a portal", kit.name));
                }
                continue;
            }
            let way_in =
                reach.sealed() == Some(false) || reach.linked(&plan.teleporters) == Some(true);
            if !reach.exits(&plan.quest) || !way_in {
                failed.push(format!("{} seed {seed}", kit.name));
            }
        }
    }
    assert!(
        failed.is_empty(),
        "{} of {layouts}: {failed:?}",
        failed.len()
    );
}

/// Every name a dungeon quest gives its mob is a key of the install's English, so its HUD line
/// reads "Slay the Dark Fae King!" and never the key (the owner's "Slay the
/// $fae_darkfae_mwarrior": a fae lesser boss drawn from the dungeon mobs, which no language names;
/// FACT the client shows a missing key as it is, `WorldContent::mob_name`). A quest's mob is its
/// biome's draw for the role whatever the kit, so this goes over each biome's lairs' bosses and,
/// where its hexes hold large dungeons, a large dungeon's boss and lesser bosses, and over the
/// biomes and classes of the archive's dungeons when `TRV_DUNGEON_ARCHIVE` names it.
#[test]
fn every_dungeon_quest_names_its_mob_by_a_key_of_the_installs_english() {
    use libretrv_content::Install;
    use libretrv_content::tables::LanguageTable;
    let Some(root) = crate::common::install_root() else {
        return;
    };
    let install = Install::open(&root).unwrap();
    let content = libretrv_world::WorldContent::from_install(&install, "en").unwrap();
    let english = LanguageTable::load(&install, "en").unwrap();
    let data = &content.data;
    let mut dungeons: BTreeSet<(Biome, bool)> = BTreeSet::new();
    for biome in Biome::ALL {
        dungeons.insert((biome, false));
        if data.dungeon_row(biome).large > 0.0 {
            dungeons.insert((biome, true));
        }
    }
    if let Ok(root) = std::env::var("TRV_DUNGEON_ARCHIVE") {
        let kinds = &KitData::builtin().kinds;
        let (archive, _) = load_archive(Path::new(&root), kinds, &KitLimits::DEFAULT).unwrap();
        let files = Arc::new(FilePieces::new(KitLimits::DEFAULT));
        let kits = Kits::archive(archive, files, &[]);
        for (_, draw) in kits.draws().filter(|(_, draw)| draw.out.is_none()) {
            let large = draw.class == KitClass::Large;
            dungeons.extend(draw.biomes.iter().map(|&biome| (biome, large)));
        }
    }
    let mut unnamed = BTreeSet::new();
    for (biome, large) in dungeons {
        let mobs = data.biome(biome);
        // The boss's quest, then a large dungeon's lesser bosses' (`Instance::wake`'s draws).
        let bosses = if large {
            mobs.large_bosses.or(&mobs.bosses)
        } else {
            &mobs.bosses
        };
        let mut quarries: Vec<_> = bosses.mobs().map(|kind| (kind, large)).collect();
        if large {
            let lesser = mobs.mini_bosses.or(&mobs.dungeon_mobs);
            quarries.extend(lesser.mobs().map(|kind| (kind, false)));
        }
        for (kind, as_large) in quarries {
            let key = content.mob_name(kind, as_large);
            if english.get(&key).is_none() {
                unnamed.insert(format!("{} {}: {key}", biome.name(), data.mob(kind).name));
            }
        }
    }
    assert!(unnamed.is_empty(), "{unnamed:?}");
}

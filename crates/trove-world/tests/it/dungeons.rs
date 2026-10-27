//! Dungeons of the owner's kits (docs/research/w11-dungeons.md), when `TROVEPS_DUNGEONS` names
//! the folder: every kit read and assembled, and adventure worlds of three tiers placing them.
//! Counts only: nothing of the kits is printed or kept.

use std::sync::Arc;
use std::time::Instant;

use trove_content::dungeon::{KitLimits, load_kits};
use trove_world::AdventureGround;
use trove_world::dungeons::{FilePieces, Kits, Spot, assemble, kit_biome};
use trove_world::worlds::{TierWorld, ZoneLevel};

#[test]
fn private_the_owners_kits_assemble_and_stand_in_the_worlds() {
    let Ok(dir) = std::env::var("TROVEPS_DUNGEONS") else {
        return;
    };
    let started = Instant::now();
    let (kits, failed) = load_kits(std::path::Path::new(&dir), &KitLimits::DEFAULT).unwrap();
    let assembled = kits.iter().filter(|kit| assemble(kit, 1).is_some()).count();
    let placed = kits
        .iter()
        .filter(|kit| kit_biome(&kit.name).is_some())
        .count();
    println!(
        "kits {} (unreadable {}), assembled {assembled}, with a biome {placed}, in {:?}",
        kits.len(),
        failed.len(),
        started.elapsed()
    );
    assert!(assembled * 10 >= kits.len() * 9, "most kits assemble");
    let kits = Kits::new(kits, Arc::new(FilePieces::new(KitLimits::DEFAULT)));
    for (tier, seed) in [(0, 101), (1, 42), (3, 7)] {
        let world = TierWorld::new(ZoneLevel::new(tier).unwrap(), seed);
        let ground = AdventureGround::new(world, crate::worlds::template())
            .unwrap()
            .with_dungeons(kits.clone());
        let started = Instant::now();
        let mapped = ground.mapped_dungeons();
        let spent = started.elapsed();
        let bosses = mapped
            .iter()
            .filter(|(_, d)| d.spots().iter().any(|(spot, _)| *spot == Spot::Boss))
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
        println!(
            "tier {tier}: {} dungeons on the map ({bosses} with a boss) placed in {spent:?}; {columns} columns of one in {:?}",
            mapped.len(),
            started.elapsed()
        );
        assert!(!mapped.is_empty());
    }
}

/// troved's own lairs from the install, when `TROVE_INSTALL` names one: both read, assemble and
/// stand in a world's biomes.
#[test]
fn troveds_own_lairs_stand_in_a_world() {
    let Some(root) = crate::common::install_root() else {
        return;
    };
    let install = trove_content::Install::open(&root).unwrap();
    let kits = trove_world::dungeons::own_lairs(&install);
    assert_eq!(kits.list().len(), trove_world::dungeons::OWN_LAIRS.len());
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

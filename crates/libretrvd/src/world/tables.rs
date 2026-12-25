//! The game tables the worlds need, the block palette and the class table, and where trvd gets
//! them (`world.content` in `trvd.yaml`).

use std::path::Path;
use std::sync::Arc;

use libretrv_content::Install;
use libretrv_content::tables::{
    Behaviour, ClassInfo, PlacementMaterial, Prefab, Prefabs, prefab_key,
};
use libretrv_world::data::Data;
use libretrv_world::mobs::{CREATURE_KIND, firefly_bullet, firefly_shooter};
use libretrv_world::{
    BlockCatalog, BlockKey, ClassCatalog, MobKind, ObjectCatalog, ShooterBasic, WorldContent,
    WorldError,
};
use serde::Deserialize;

/// The language whose display names the class table carries (only logs show them).
pub(crate) const LOCALE: &str = "en";

/// Where the block palette and the class table come from (`world.content`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ContentSource {
    /// Read from the install.
    #[default]
    Install,
    /// The built-in stand-in.
    Placeholder,
}

impl std::fmt::Display for ContentSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Install => "install",
            Self::Placeholder => "placeholder",
        })
    }
}

/// The 20 class file stems of build 103-455.
pub const PLACEHOLDER_CLASS_STEMS: [&str; 20] = [
    "adventurer",
    "bard",
    "candybarbarian",
    "chloromancer",
    "crimefighter",
    "dinotamer",
    "dinotamer_ultimate",
    "dracolyte",
    "dracolyte_ultimate",
    "faetrickster",
    "gunslinger",
    "icemage",
    "knight",
    "lunarlancer",
    "neonninja",
    "piratelord",
    "shadowhunter",
    "solarion",
    "spirittank",
    "tombraiser",
];

/// The placeholder palette, in palette order: one block for each prefix the flat worlds look for,
/// under names no real palette has.
pub const PLACEHOLDER_BLOCKS: [&str; 4] = [
    "placeable/block/color/placeholder_plaza",
    "placeable/block/textured/placeholder_ground",
    "placeable/block/glass/placeholder_glass",
    "placeable/block/metal/placeholder_metal",
];

/// The placeholder blocks' materials (block type, flags, value), in the forms the real palette's
/// colour, textured, glass and metal blocks take, so that their blocks have map cells
/// (`crate::world::build`).
pub(crate) const PLACEHOLDER_MATERIALS: [(i64, i64, i64); 4] = [
    (24, 0, 0x80_80_80),
    (10, 0, 1),
    (18, 3, 0x2d_3b_92),
    (24, 1, 0xc0_c0_c0),
];

/// The placeholder items that place objects, and the prefabs their objects are spawned from, in
/// the two forms of the install's object items.
pub const PLACEHOLDER_OBJECTS: [(&str, &str); 3] = [
    (
        "placeable/crafting/placeholder_station",
        "placeable/crafting/placeholder_station_interactive",
    ),
    (
        "placeable/deco/placeholder_plant",
        "placeable/deco/placeholder_plant",
    ),
    // A community chest, whose object keeps its own storage (`libretrv_world::chests`).
    (
        "placeable/placeholder_community_chest",
        "placeable/chest_community_interactive",
    ),
];

/// The placeholder content.
#[must_use]
pub fn placeholder() -> Arc<WorldContent> {
    let classes: Vec<ClassInfo> = PLACEHOLDER_CLASS_STEMS
        .iter()
        .map(|stem| ClassInfo {
            id: (*stem).to_owned(),
            display_key: None,
            display_name: None,
            is_variant: stem.ends_with("_ultimate"),
        })
        .collect();
    let blocks = BlockCatalog::from_keys(PLACEHOLDER_BLOCKS.iter().zip(PLACEHOLDER_MATERIALS).map(
        |(path, (block_type, flags, value))| {
            BlockKey::with_material(
                *path,
                PlacementMaterial {
                    block_type,
                    flags,
                    value,
                },
            )
        },
    ));
    let classes = ClassCatalog::from_classes(&classes);
    match (blocks, classes) {
        (Ok(blocks), Ok(classes)) => {
            let mut content =
                WorldContent::new(blocks, classes).with_objects(ObjectCatalog::from_pairs(
                    PLACEHOLDER_OBJECTS
                        .iter()
                        .map(|(item, spawn)| ((*item).to_owned(), (*spawn).to_owned())),
                ));
            content.prefabs = stand_ins(&content.data);
            content.mob_kinds = MobKind::all(
                &content.data,
                &content.prefabs,
                &content.attacks,
                &content.swings,
                &content.keys,
                &content.shots,
            );
            Arc::new(content)
        }
        // The constants are valid; an empty content would only fail later and louder.
        _ => Arc::new(WorldContent::new(
            BlockCatalog::default(),
            ClassCatalog::default(),
        )),
    }
}

/// The placeholder's prefabs, stand-ins for what the install's hold: a creature
/// for each mob of `data`'s roster, a shooter and its bullet, the dungeon chest and the community
/// chest.
fn stand_ins(data: &Data) -> Prefabs {
    let firefly = ShooterBasic::FIREFLY;
    let shooter = Behaviour {
        class: "shooterBasic".to_owned(),
        near: firefly.keep_away,
        reach: firefly.range,
        give_up: firefly.give_up,
        back_away: firefly.back_away,
        ..Behaviour::DEFAULT
    };
    let mobs = data.roster().flat_map(|(_, mob)| {
        let shoots = mob.shot.is_some();
        let body = Prefab {
            path: prefab_key(&mob.prefab),
            kind: CREATURE_KIND,
            behaviour: shoots.then(|| shooter.clone()),
            ..Prefab::default()
        };
        let ability = shoots.then(|| Prefab {
            path: prefab_key(&mob.ability),
            shooter: Some(Box::new(firefly_shooter())),
            ..Prefab::default()
        });
        std::iter::once(body).chain(ability)
    });
    // A lair's chest and a recipe lair's, of 3 hits.
    let chest = |class| Prefab {
        path: prefab_key(data.prop_prefab(libretrv_world::dungeon_runs::Prop::Chest(
            libretrv_world::worlds::Biome::Sea,
            class,
        ))),
        stats: Some(vec![0.0, 0.0, 3.0]),
        ..Prefab::default()
    };
    let chests = [
        chest(libretrv_world::dungeons::KitClass::Lair),
        chest(libretrv_world::dungeons::KitClass::Recipe),
        Prefab {
            path: libretrv_world::chests::COMMUNITY_CHESTS[0].to_owned(),
            slots: Some(16),
            ..Prefab::default()
        },
    ];
    // The club chests, of 0xD8 kinds 1 and 2.
    let club_chests =
        (libretrv_world::chests::CLUB_CHESTS.iter().zip(1..)).map(|(path, kind)| Prefab {
            path: (*path).to_owned(),
            chest_kind: Some(kind),
            ..Prefab::default()
        });
    let chests = chests.into_iter().chain(club_chests);
    Prefabs::from_prefabs(mobs.chain(chests).chain([firefly_bullet()]))
}

/// Reads the palette, the class table and the class abilities' tables from the install at
/// `install` (read-only).
pub fn from_install(install: &Path) -> Result<Arc<WorldContent>, WorldError> {
    of_install(&Install::open(install)?)
}

/// [`from_install`] of an install already open; the delve prefabs' files are kept for their
/// whole-prefab full form (`protocol::delves::full::keep`).
pub fn of_install(install: &Install) -> Result<Arc<WorldContent>, WorldError> {
    // The effects the calendar puts on players, which nothing else of the world reaches.
    let calendar = crate::world::content::CalendarData::builtin().effects();
    let content = WorldContent::from_install_with(install, LOCALE, calendar)?;
    let paths = crate::protocol::delves::full::delve_paths(&content.prefabs);
    crate::protocol::delves::full::keep(paths.iter().map(String::as_str), |path| {
        install.read(path).ok()
    });
    Ok(Arc::new(content))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_placeholder_is_a_valid_content() {
        let content = placeholder();
        assert_eq!(content.classes.len(), PLACEHOLDER_CLASS_STEMS.len());
        assert_eq!(content.blocks.len(), PLACEHOLDER_BLOCKS.len());
        // Numbered by sorted stem like a real table: adventurer 0, tombraiser 19.
        assert_eq!(
            content.classes.by_key("tombraiser").map(|class| class.id.0),
            Some(19)
        );
        assert_eq!(
            content.classes.default_class().map(|class| class.0),
            Some(0)
        );
        assert!(libretrv_world::FlatWorlds::new(&content.blocks).is_ok());
        assert_eq!(content.objects.len(), PLACEHOLDER_OBJECTS.len());
        for (item, _) in PLACEHOLDER_OBJECTS {
            assert!(
                content.blocks.item_block(item).is_none(),
                "{item} places no block"
            );
        }
    }

    /// The install's content holds every prop a dungeon stands: a prism with the tag that drops its
    /// Radiant Shard, a Dark Heart with the body its start opens.
    #[test]
    fn dungeon_props_are_read_from_the_install() {
        let Some(root) = std::env::var_os("TRV_INSTALL").map(std::path::PathBuf::from) else {
            eprintln!("TRV_INSTALL is not set: skipped");
            return;
        };
        use libretrv_world::dungeon_runs::Prop;
        let content = from_install(&root).unwrap();
        let read = |path: &str| content.prefabs.get(path);
        for path in content.data.prop_prefabs() {
            assert!(read(path).is_some(), "{path}");
        }
        let prism = read(content.data.prop_prefab(Prop::Prism)).unwrap();
        assert_eq!(prism.tags, ["harvestingradiantprism"]);
        let heart = read(content.data.prop_prefab(Prop::DarkHeart)).unwrap();
        assert!(heart.rigid_body.is_some());
    }

    /// Every creature the worlds hold whose prefab names a trophy drops one, and every item the
    /// drop tables name is the install's.
    #[test]
    fn drop_tables_fit_the_install() {
        let Some(root) = std::env::var_os("TRV_INSTALL").map(std::path::PathBuf::from) else {
            eprintln!("TRV_INSTALL is not set: skipped");
            return;
        };
        let content = from_install(&root).unwrap();
        let tables = &content.loot_tags;
        for item in tables.items() {
            assert!(content.items.get(item).is_some(), "{item}");
        }
        let mut trophies = 0;
        for (_, mob) in content.data.roster() {
            let tags = content.prefabs.get(&mob.prefab).map(|prefab| &prefab.tags);
            for tag in tags.into_iter().flatten() {
                if tag.to_ascii_lowercase().contains("trophy") {
                    assert!(!tables.rolls(tag).is_empty(), "{}: {tag}", mob.prefab);
                    trophies += 1;
                }
            }
        }
        assert!(trophies > 100, "{trophies}");
    }

    /// Every player sees every mob the worlds may spawn: none is of a prefab shown to those on a
    /// quest alone, which fights the others unseen.
    #[test]
    fn roster_mobs_are_shown_to_all() {
        let Some(root) = std::env::var_os("TRV_INSTALL").map(std::path::PathBuf::from) else {
            eprintln!("TRV_INSTALL is not set: skipped");
            return;
        };
        let content = from_install(&root).unwrap();
        // One that is, so that the gates are known to be read.
        let quest_yeti = "npc/events/dec2021/daily_snowfest_yeti";
        assert!(content.visibility.gate(quest_yeti).is_some());
        for (_, mob) in content.data.roster() {
            assert_eq!(content.visibility.gate(&mob.prefab), None, "{}", mob.prefab);
        }
    }

    #[test]
    fn a_missing_install_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(from_install(&dir.path().join("nowhere")).is_err());
    }
}

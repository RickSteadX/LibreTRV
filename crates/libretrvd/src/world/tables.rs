//! The game tables the worlds need, the block palette and the class table, and where trvd gets
//! them (`world.content` in `trvd.yaml`).
//!
//! - [`ContentSource::Install`], the default: libretrv-content reads both from the user's install,
//!   read-only (`prefabs/blocks/mapping/mapping.binfab`, `prefabs/class/*.binfab`, display names
//!   from `languages/en/`), through `libretrv_world::WorldContent::from_install`, which also reads
//!   the class abilities' uses and the effects and ability entities they reach
//!   (`libretrv_content::tables::AbilityUses::load`) and logs their counts. trvd refuses to start
//!   when that fails.
//! - [`ContentSource::Placeholder`]: a stand-in for test fixtures and dry runs on an install
//!   without archives. Its class table lists the 20 class file stems of build 103-455
//!   (docs/research/s6-content-census.md section 4) without display names, so class numbers mean
//!   the same as with that build's own table. Its palette has four made-up blocks, and two
//!   made-up items place objects ([`PLACEHOLDER_OBJECTS`]); its ability tables are empty, so no
//!   ability is engine-ready, and its prefabs stand in for the install's mobs and chests
//!   ([`placeholder`]). Never for play: blocks and objects saved under it name placeholder
//!   paths that a real install does not have.
//!
//! [`crate::ServerBuilder`] uses the placeholder unless it is given content
//! ([`crate::ServerBuilder::world_content`]), which suits its tests; the binary always passes what
//! `world.content` names.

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
    /// Read from the install (module docs).
    #[default]
    Install,
    /// The built-in stand-in (module docs).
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

/// The 20 class file stems of build 103-455 (docs/research/s6-content-census.md section 4).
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
/// colour, textured, glass and metal blocks take (docs/research/s6-content-census.md §5.1), so
/// that their blocks have map cells (`crate::world::build`).
pub(crate) const PLACEHOLDER_MATERIALS: [(i64, i64, i64); 4] = [
    (24, 0, 0x80_80_80),
    (10, 0, 1),
    (18, 3, 0x2d_3b_92),
    (24, 1, 0xc0_c0_c0),
];

/// The placeholder items that place objects, and the prefabs their objects are spawned from, in
/// the two forms of the install's object items (docs/research/s9-map-columns.md section 14).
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

/// The placeholder content (module docs).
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

/// The placeholder's prefabs, stand-ins for what the install's hold (FACT, theirs): a creature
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
    // The club chests, of 0xD8 kinds 1 and 2 (FACT, the install).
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
///
/// # Errors
///
/// [`WorldError`] when the install or one of its tables cannot be read.
pub fn from_install(install: &Path) -> Result<Arc<WorldContent>, WorldError> {
    of_install(&Install::open(install)?)
}

/// [`from_install`] of an install already open; the delve prefabs' files are kept for their
/// whole-prefab full form (`protocol::delves::full::keep`, D3b).
///
/// # Errors
///
/// [`WorldError`] when one of its tables cannot be read.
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

    #[test]
    fn a_missing_install_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(from_install(&dir.path().join("nowhere")).is_err());
    }
}

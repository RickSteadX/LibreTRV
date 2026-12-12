//! A cave's world (G1): its setup from the factory's cave line, its ground grown on the cave
//! kits ([`libretrv_world::geode::ground::CaveGround::build`]), and its cave kept by the instance.
//! Its entry's columns are the manifest's ([`super::entry::manifest`]); no protected area.

use std::sync::Arc;
use std::time::Instant;

use libretrv_world::geode::Cave;
use libretrv_world::geode::ground::{Built, CaveGround};
use libretrv_world::{
    ColumnSet, ColumnTerrain, InstanceConfig, InstanceSetup, Position, WorldError, WorldSpec,
};

use super::super::AdventureGrounds;

/// Where a made cave's first player arrives: over the entrance's floor (OBSERVED; the value is
/// data/geode/world.yaml's `arrival.fresh`, which a test holds this to).
#[cfg(test)]
pub(crate) const ARRIVAL: [f32; 3] = [32.5, 217.001, 31.5];

/// A cave's world's setup (the factory's cave line): cave `<x>` of its name, its ground of its
/// seed on `adventure`'s cave kits (none read: the stub's), streamed as an adventure world's
/// columns, its entry the manifest's columns, its players standing on the arrival.
///
/// # Errors
///
/// [`WorldError::InvalidConfig`] for a world whose name names no cave.
pub(crate) fn setup(
    spec: &WorldSpec<'_>,
    content: &libretrv_world::WorldContent,
    adventure: &AdventureGrounds,
    config: &InstanceConfig,
) -> Result<InstanceSetup, WorldError> {
    let letter = Cave::letter_of(spec.name).ok_or_else(|| {
        WorldError::InvalidConfig(format!(
            "{}: a cave's world is named geode_cave_<x>-<n>",
            spec.name
        ))
    })?;
    let seed = u64::from_ne_bytes(spec.seed.unwrap_or_default().to_ne_bytes());
    let kits = adventure.cave_kits.clone().unwrap_or_default();
    let Built {
        ground,
        sites,
        tiers,
    } = CaveGround::build(&kits, letter, seed);
    let ground = Arc::new(ground.with_shell(adventure.template.clone()));
    let [x, y, z] = super::entry::data().arrival.fresh.at;
    let set = ColumnSet::geode(
        Arc::clone(&ground),
        super::entry::manifest(),
        adventure.template.clone(),
    )?;
    let terrain = ColumnTerrain::from_set_at(set, &content.blocks, Position::new(x, y, z))?;
    let mut config = config.clone();
    config.stream = Some(adventure.stream);
    let cave = Cave::new(letter, seed, Instant::now(), ground, sites, tiers);
    Ok(InstanceSetup {
        config,
        generator: Box::new(adventure.pooled(terrain)),
        initial_protection: Vec::new(),
        initial_objects: Vec::new(),
        geode: Some(Box::new(cave)),
    })
}

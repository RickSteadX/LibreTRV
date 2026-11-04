//! The entity finder 0x1B0: the targets an ability or an effect picks about its caster
//! (docs/abilities-plan.md step 6; docs/research/abilities-icemage.md, "the note" below, section
//! 4.3). It is no kin of [`crate::finder`], which finds items by name for admins.
//!
//! FACT, the authority's code (`FUN_1406c6ce0` → `FUN_1406c6350`): candidates come from the
//! finder's source within its shape about the caster, pass its filter, are sorted by its sort and
//! cut to its count, f0 (+0x68). The Big Chill's: the source `Chunk` within radius 6, the filter
//! `SetAll` of `Hostile` and `Hurtable`, the sort `Random`, 5 kept (FACT, the install); the
//! knight's `shield_heal_redirect_spawner`: `Chunk` within radius 8, `Friendly`, `None`, f0 −4
//! (FACT, the install). [`trove_content::tables::Finder`] holds those fields.
//!
//! `find (sim, caster, finder, now)`, which a finder's cast calls at the hand-off
//! (`Instance::cast`) and a periodic spawner at each fire (`crate::effects`), runs them so:
//!
//! | Part | What troved does | Basis |
//! |---|---|---|
//! | source | [`CHUNK`]: the live mobs, the players alive and done loading, and for a player's chain the props its hits take (`Sim::takes_hits`: the dungeon chests alive and the armed Cursed Skulls, on which what a finder applies takes nothing, as a prop holds no effects), never the caster nor, for an ability entity, the player or mob that cast its chain (the candidates of the entities' hits, [`super`]), but for [`IS_OWNER`] the caster's owner, whose bodies meet the shape about the caster's feet, turned by its facing (a body an upright column as a melee hit meets); any other source finds none | FACT the source class; INFERRED the shape a sphere for the KShape f0 1 (the note's section 2.1); ours the bodies, and nothing for another source |
//! | filter | every class of a [`SET_ALL`] set, or the plain filter, must pass: [`HOSTILE`] the candidates hostile to the caster (a player caster's: the mobs, the other players and their minions in a PvP world and the props its hits take), [`FRIENDLY`] those on its side (a player caster's: its own minions, and the other players and theirs outside a PvP world; never a chest), [`HURTABLE`] those the caster can hurt, in troved the hostile ones (a player caster's: every live mob, the other players and their minions in a PvP world and the props its hits take; a mob caster's: the players and their minions), [`IS_OWNER`] the caster's owner, or the caster without one (FACT `FUN_1406c29c0`); any other class passes none, and no filter passes every one | FACT the class names; INFERRED their meaning; ours the sides (troved has no parties) |
//! | sort | [`RANDOM`]: shuffled with the instance's own dice, which its engine's hits roll too ([`crate::combat`]); [`NONE`] keeps the source's order, the mobs in spawn order, the players in session order, then the props by id | FACT the class names; ours the order |
//! | count | f0; every candidate for f0 below 0 | FACT f0 (+0x68), the plan's rule for a negative one |
//!
//! `hostile_in` is the same search for a 0x108 without a finder, its own shape's hostiles (FACT
//! `FUN_1405fc160`, `FUN_1406c2360`), and for a 0x244's pulse.
//!
//! No position goes to a log.

use std::time::Instant;

use tracing::debug;
use trove_content::tables::{Finder, MeleeShape};

use super::Target;
use crate::combat::{Dice, MeleeReach};
use crate::events::EntityId;
use crate::instance::Sim;

/// The source class that finds candidates in the finder's shape about the caster (FACT, the
/// install: every class ability's 0x1B0).
pub const CHUNK: &str = "Chunk";

/// The filter class whose set's classes must all pass (FACT, the install: The Big Chill's).
pub const SET_ALL: &str = "SetAll";

/// The filter class of the candidates hostile to the caster (FACT, the install; INFERRED its
/// meaning).
pub const HOSTILE: &str = "Hostile";

/// The filter class of the candidates the caster can hurt: in troved those hostile to it, a
/// player caster's live mobs, PvP foes and the props its hits take (`Sim::takes_hits`), a mob
/// caster's players (FACT, the install; INFERRED its meaning, ours that troved keeps no foe the
/// caster cannot hurt).
pub const HURTABLE: &str = "Hurtable";

/// The filter class of the candidates on the caster's side (FACT, the install: the knight's;
/// INFERRED its meaning).
pub const FRIENDLY: &str = "Friendly";

/// The filter class of the caster's owner (FACT `FUN_1406c29c0`; the install: a boomerang's catch).
pub const IS_OWNER: &str = "IsOwner";

/// The sort class that shuffles the candidates (FACT, the install: The Big Chill's).
pub const RANDOM: &str = "Random";

/// The sort class that keeps the candidates' order (FACT, the install: the knight's).
pub const NONE: &str = "None";

/// The entities `finder` picks about `caster`, a player, a mob or an ability entity of `sim`'s
/// instance, at `now` (module docs), in the finder's order; none for a caster the instance does
/// not hold. A random sort rolls the instance's own dice (`Sim::dice`).
pub(crate) fn find(
    sim: &mut Sim,
    caster: EntityId,
    finder: &Finder,
    now: Instant,
) -> Vec<EntityId> {
    let mut found = candidates(sim, caster, finder, now);
    match finder.sort.as_str() {
        RANDOM => shuffle(&mut found, &mut sim.dice),
        NONE | "" => {}
        other => debug!(
            sort = other,
            "a finder's sort the engine does not run; kept in order"
        ),
    }
    if let Ok(count) = usize::try_from(finder.count) {
        found.truncate(count);
    }
    found
}

/// The candidates of `finder` about `caster` that pass its filter, in the source's order (module
/// docs).
fn candidates(sim: &Sim, caster: EntityId, finder: &Finder, now: Instant) -> Vec<EntityId> {
    if finder.source != CHUNK {
        debug!(source = %finder.source, "a finder's source the engine does not run; none found");
        return Vec::new();
    }
    let (Some(shape), Some(at)) = (finder.shape, sim.at(caster, now)) else {
        return Vec::new();
    };
    let yaw = sim.yaw(caster).unwrap_or(0.0);
    let classes: Vec<&str> = finder.filters().collect();
    let owner = sim.ents.owner.get(&caster).copied().unwrap_or(caster);
    let mut targets = sim.targets(caster, now);
    if classes.contains(&IS_OWNER) && targets.iter().all(|target| target.entity != owner) {
        targets.extend(sim.own_target(owner, now));
    }
    targets
        .into_iter()
        .filter(|target| meets(shape, at, yaw, target))
        .filter(|target| classes.iter().all(|class| passes(class, target, owner)))
        .map(|target| target.entity)
        .collect()
}

/// The entities hostile to `holder` that `shape` about it, or at `place` facing its yaw, meets at
/// `now` (module docs); none for a holder the instance does not hold.
pub(crate) fn hostile_in(
    sim: &Sim,
    holder: EntityId,
    place: Option<([f32; 3], f32)>,
    shape: MeleeShape,
    now: Instant,
) -> Vec<Target> {
    let place = place.or_else(|| Some((sim.at(holder, now)?, sim.yaw(holder).unwrap_or(0.0))));
    let Some((at, yaw)) = place else {
        return Vec::new();
    };
    sim.targets(holder, now)
        .into_iter()
        .filter(|target| target.hostile && meets(shape, at, yaw, target))
        .collect()
}

/// Whether `target`'s body meets `shape` about feet at `at`, facing `yaw` (module docs).
fn meets(shape: MeleeShape, at: [f32; 3], yaw: f32, target: &Target) -> bool {
    let reach = MeleeReach {
        shape,
        on_bone: false,
        sweep: None,
    };
    target.reached(&reach, at, Some(yaw))
}

/// Whether `target` passes the filter class `class` (module docs).
fn passes(class: &str, target: &Target, owner: EntityId) -> bool {
    match class {
        // Ours: troved keeps no target its foe cannot hurt, so what is hostile is hurtable.
        HOSTILE | HURTABLE => target.hostile,
        FRIENDLY => !target.hostile,
        IS_OWNER => target.entity == owner,
        // A set with no class of its own passes all.
        SET_ALL => true,
        other => {
            debug!(
                class = other,
                "a finder's filter the engine does not run; it passes none"
            );
            false
        }
    }
}

/// Shuffles `found` with `dice` (Fisher and Yates).
fn shuffle(found: &mut [EntityId], dice: &mut Dice) {
    for last in (1..found.len()).rev() {
        #[allow(clippy::cast_possible_truncation)]
        let pick = (dice.roll() % (last as u64 + 1)) as usize;
        found.swap(last, pick);
    }
}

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
//! | source | [`CHUNK`]: for its world types players or creatures, the live mobs, the players alive and done loading, and for a player's chain the props its hits take (`Sim::takes_hits`: the dungeon chests alive and the armed Cursed Skulls, on which what a finder applies takes nothing, as a prop holds no effects), never the caster nor, for an ability entity, the player or mob that cast its chain (the candidates of the entities' hits, [`super`]), but for [`IS_OWNER`] the caster's owner, whose bodies meet the shape about the caster's feet, turned by its facing (a body an upright column as a melee hit meets); then for its type 40 the stationary targets standing in the shape's box about the caster, axis-aligned, its edge in; any other source finds none | FACT the source class, its types and the box (`FUN_1406c80e0`, `FUN_1407f2e90`, `FUN_1408b94c0`); INFERRED the shape a sphere for the KShape f0 1 (the note's section 2.1); ours the bodies, a shape but a box taken as a cube of its extent for the targets, and nothing for another source |
//! | source | [`PHYSICS`]: the same candidates, whose physics bodies (a player's capsule, a mob's capsule or compound shapes, else the column) meet the shape at the caster's bone, posed as its gates are (`Sim::anchor`), its offset in the bone's frame and turned with it, else at its feet with its offset in its facing's frame; the source's groups and mask are not read (128 and 1038 in each of the install's, which meet a player's body and a mob's) | FACT the place, the turn and the gather (`FUN_1406c6fb0`, `FUN_1406c7050`, `FUN_1406c70e0`, `FUN_1406c7280`); ours the bodies' models |
//! | filter | every class of a [`SET_ALL`] set, or the plain filter, must pass: [`HOSTILE`] the candidates hostile to the caster (a player caster's: the mobs, the other players and their minions in a PvP world and the props its hits take), [`FRIENDLY`] those on its side (a player caster's: its own minions, and the other players and theirs outside a PvP world; never a chest), [`HURTABLE`] those the caster can hurt, in troved the hostile ones (a player caster's: every live mob, the other players and their minions in a PvP world and the props its hits take; a mob caster's: the players and their minions), [`IS_OWNER`] the caster's owner, or the caster without one (FACT `FUN_1406c29c0`), `HasTag` those holding its tag (`Sim::holds_tag`, a stationary target its own; FACT `FUN_1406c5b10`); any other class passes none, a stationary target only `HasTag`, and no filter passes every one | FACT the class names; INFERRED their meaning; ours the sides (troved has no parties) |
//! | sort | [`RANDOM`]: shuffled with the instance's own dice, which its engine's hits roll too ([`crate::combat`]); [`NONE`] keeps the source's order, the mobs in spawn order, the players in session order, then the props by id | FACT the class names; ours the order |
//! | count | f0; every candidate for f0 below 0 | FACT f0 (+0x68), the plan's rule for a negative one |
//!
//! A stationary target is a server entity (world type 40) tagged [`STATIONARY_TARGET`], which no
//! client is told of: one at a woken dungeon's part that holds a tag-63 cell, at its first such
//! cell and its boss spot's height ([`crate::dungeons::PlacedDungeon::stationary_targets`]), and
//! one at a `!titan` birth's spot, gone with it (ours; the owner's Shadow Titans DN Q1).
//!
//! `hostile_in` is the same search for a 0x108 without a finder, its own shape's hostiles about
//! its holder or at a mob's posed bone, turned with it (FACT `FUN_1405fc160`, `FUN_1406c2360`),
//! and for a 0x244's pulse.
//!
//! No position goes to a log.

use std::sync::Arc;
use std::time::Instant;

use tracing::debug;
use trove_content::tables::{CANDIDATE_TYPES, Finder, HAS_TAG, MeleeShape, SERVER_ENTITY};

use super::{Target, UNTURNED, cells};
use crate::combat::{Anchor, Dice, MeleeReach, Sweep};
use crate::events::EntityId;
use crate::instance::Sim;

/// The source class that finds candidates in the finder's shape about the caster (FACT, the
/// install: every class ability's 0x1B0).
pub const CHUNK: &str = "Chunk";

/// The source class that finds candidates whose physics bodies meet the finder's shape at the
/// caster's bone (FACT, the install: the Dreadnought's shaped hits).
pub const PHYSICS: &str = "Physics";

/// A stationary target's one tag, which the Dreadnought's finders look for (FACT: an exe string,
/// read by `FUN_14077a720` alone).
pub const STATIONARY_TARGET: &str = "stationarytarget";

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

/// Whether `finder` finds anyone about `caster` at `now`: a `finder` gate's draw (module docs;
/// Shadow Titans step DN5).
pub(crate) fn finds(sim: &Sim, caster: EntityId, finder: &Finder, now: Instant) -> bool {
    !candidates(sim, caster, finder, now).is_empty()
}

/// The candidates of `finder` about `caster` that pass its filter, in the source's order (module
/// docs).
fn candidates(sim: &Sim, caster: EntityId, finder: &Finder, now: Instant) -> Vec<EntityId> {
    let physics = finder.source == PHYSICS;
    if finder.source != CHUNK && !physics {
        debug!(source = %finder.source, "a finder's source the engine does not run; none found");
        return Vec::new();
    }
    let (Some(shape), Some(at)) = (finder.shape, sim.at(caster, now)) else {
        return Vec::new();
    };
    let yaw = sim.yaw(caster).unwrap_or(0.0);
    let placed = physics.then(|| {
        let (bone, offset) = (finder.bone.as_deref(), finder.offset);
        let anchor = bone.and_then(|bone| sim.anchor(caster, bone, offset, now));
        let anchor = anchor.unwrap_or(Anchor {
            at: offset,
            turn: UNTURNED,
        });
        let sweep = Sweep::new([anchor]).map(Arc::new);
        MeleeReach {
            shape,
            on_bone: true,
            sweep,
        }
    });
    let classes: Vec<&str> = finder.filters().collect();
    let owner = sim.ents.owner.get(&caster).copied().unwrap_or(caster);
    let tag = finder.tag.as_ref().map(|(tag, _)| tag.as_str());
    let holds = |id| tag.is_some_and(|tag| sim.holds_tag(id, tag));
    let takes = |kinds: &[i64]| physics || finder.types.iter().any(|kind| kinds.contains(kind));
    let mut targets = if takes(&CANDIDATE_TYPES) {
        sim.targets(caster, now)
    } else {
        Vec::new()
    };
    if classes.contains(&IS_OWNER) && targets.iter().all(|target| target.entity != owner) {
        targets.extend(sim.own_target(owner, now));
    }
    let found = targets
        .into_iter()
        .filter(|target| match &placed {
            Some(reach) => touches(reach, at, yaw, target),
            None => meets(shape, at, yaw, target),
        })
        .filter(|target| (classes.iter()).all(|class| passes(class, target, owner, holds)))
        .map(|target| target.entity);
    // The stationary targets in the shape's box about the source, edge in (module docs).
    let centre: [f32; 3] = cells::turned(finder.offset, yaw);
    let half = match shape {
        MeleeShape::Box { size } => size.map(|axis| axis / 2.0),
        other => [other.extent(); 3],
    };
    let inside = |id: &EntityId| {
        let spot = sim.at(*id, now).unwrap_or([f32::MAX; 3]);
        (0..3).all(|k| (spot[k] - at[k] - centre[k]).abs() <= half[k])
    };
    let taken = takes(&[SERVER_ENTITY]) && !physics;
    let marks = sim.ents.marker.keys().filter(|id| taken && inside(id));
    // A stationary target passes `HasTag` alone (module docs).
    let held = |class: &&str, id| *class == SET_ALL || *class == HAS_TAG && holds(id);
    let marks = marks.filter(|&&id| classes.iter().all(|class| held(class, id)));
    found.chain(marks.copied()).collect()
}

/// The entities hostile to `holder` that `shape` about it, or at `anchor` in its frame, meets at
/// `now` (module docs); none for a holder the instance does not hold.
pub(crate) fn hostile_in(
    sim: &Sim,
    holder: EntityId,
    anchor: Option<Anchor>,
    shape: MeleeShape,
    now: Instant,
) -> Vec<Target> {
    let Some(at) = sim.at(holder, now) else {
        return Vec::new();
    };
    let reach = MeleeReach {
        shape,
        on_bone: anchor.is_some(),
        sweep: anchor.and_then(|anchor| Sweep::new([anchor])).map(Arc::new),
    };
    let yaw = sim.yaw(holder).unwrap_or(0.0);
    sim.targets(holder, now)
        .into_iter()
        .filter(|target| target.hostile && target.reached(&reach, at, Some(yaw)))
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

/// Whether `target`'s physics body meets `reach` from feet at `at`, facing `yaw`: each capsule of
/// it, else the column a melee hit meets (module docs).
fn touches(reach: &MeleeReach, at: [f32; 3], yaw: f32, target: &Target) -> bool {
    let mut cores = target.cores().peekable();
    if cores.peek().is_none() {
        return target.reached(reach, at, Some(yaw));
    }
    cores.any(|core| reach.reaches_capsule(at, Some(yaw), (core.from, core.to), core.radius))
}

/// Whether `target` passes the filter class `class`, `holds` saying whether an entity holds a
/// `HasTag`'s tag (module docs).
fn passes(class: &str, target: &Target, owner: EntityId, holds: impl Fn(EntityId) -> bool) -> bool {
    match class {
        // Ours: troved keeps no target its foe cannot hurt, so what is hostile is hurtable.
        HOSTILE | HURTABLE => target.hostile,
        FRIENDLY => !target.hostile,
        IS_OWNER => target.entity == owner,
        HAS_TAG => holds(target.entity),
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

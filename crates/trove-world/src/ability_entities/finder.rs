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
//! | source | [`CHUNK`]: for its world types players or creatures, the live mobs, the players alive and done loading, and for a player's chain the props its hits take (`Sim::takes_hits`: the dungeon chests alive and the armed Cursed Skulls, on which what a finder applies takes nothing, as a prop holds no effects), never the caster nor, for an ability entity, the player or mob that cast its chain (the candidates of the entities' hits, [`super`]), for a 0x108's fire never its holder alone, and not even that with its s2.f4 (`Leaves`), but for [`IS_OWNER`] the caster's owner, whose bodies meet the shape about the caster's feet, turned by its facing (a body an upright column as a melee hit meets); for its type 39 the live bodies and fuses on either side by id, a fuse its 44 took once (ours, the bard's step BD5); then for its type 40 the stationary targets standing in the shape's box about the caster, axis-aligned, its edge in; with f1 and its type 0 and a shape of kind 0, the players anywhere in the instance, else for kind 0 none; any other source finds none | FACT the source class, its types (39 `ChunkEntity`) and the box (`FUN_1406c80e0`, `FUN_1407f2e90`, `FUN_1408b94c0`), the 0x108's leaving out (`FUN_1405fc500`), and that f1 takes type 0 whatever the shape (`FUN_1406c80e0`); INFERRED that its list is the players, ours that a shape troved runs still bounds it; INFERRED the shape a sphere for the KShape f0 1 (the note's section 2.1); ours the bodies, a shape but a box taken as a cube of its extent for the targets, and nothing for another source |
//! | source | [`PHYSICS`]: the same candidates, whose physics bodies (a player's capsule, a mob's capsule or compound shapes, else the column) meet the shape at the caster's bone, posed as its gates are (`Sim::anchor`), its offset in the bone's frame and turned with it, else at its feet with its offset in its facing's frame; the source's groups and mask are not read (128 and 1038 in each of the install's, which meet a player's body and a mob's) | FACT the place, the turn and the gather (`FUN_1406c6fb0`, `FUN_1406c7050`, `FUN_1406c70e0`, `FUN_1406c7280`); ours the bodies' models |
//! | filter | a `SetAll` set passes when all its members do, a `SetAny` one when one does, a class: [`HOSTILE`] the candidates hostile to the caster (a player caster's: the mobs, the other players and their minions in a PvP world and the props its hits take), [`FRIENDLY`] those on its side (a player caster's: its own minions, and the other players and theirs outside a PvP world; never a chest), [`HURTABLE`] those the caster can hurt, in troved the hostile ones (a player caster's: every live mob, the other players and their minions in a PvP world and the props its hits take; a mob caster's: the players and their minions), [`HOSTILE_VALID_TARGET`] those both hostile and hurtable, so the hostile ones, [`IS_OWNER`] the caster's owner, or the caster without one (FACT `FUN_1406c29c0`), `HasTag` those holding its tag (`Sim::holds_tag`, a stationary target its own; FACT `FUN_1406c5b10`), `HasComponent` those born of a prefab holding the component its f0 names ([`trove_content::tables::COMPONENT_NAMES`]; FACT `FUN_1406c5a40`), each with f1 those the caster owns, else with f2 those of the caster's owner, `preventfiltertag` the players, mobs and minions not holding its tag (FACT `0x1406c2960`); any other class passes none, a stationary target only `HasTag` of no owner test, and no filter passes every one | FACT the class names, the sets (`0x1406c2c40`, `0x1406c2b80`) and the tag tests; INFERRED the other classes' meaning (the Shadow Hunter's D8 for `hostilevalidtarget`); ours the sides (troved has no parties) |
//! | sort | [`RANDOM`]: shuffled with the instance's own dice, which its engine's hits roll too ([`crate::combat`]); [`NONE`] keeps the source's order, the mobs in spawn order, the players in session order, then the props by id; [`ENTITY_TYPE`] by each one's world entity type's place in its list (a player 0, a body or fuse 39, a stationary target 40, any other 44), a type not listed last, the source's order kept within one | FACT the class names and `EntityType`'s comparator (`0x1406c9e20`, a stable merge, −1 for a type not listed); ours the source's order and the types troved gives |
//! | count | f0, after the filter and the sort; every candidate for a filter testing an owner; else −f0 for an f0 below 0 under a [`RANDOM`] sort, and every candidate for another f0 of 0 or below | FACT f0 (+0x68), the cut's place and 0 (`FUN_1406c6350`); ours on OBSERVED the owner-tested ones (the Tomb Raiser's D14) and the random ones (one mark a pulse, the Shadow Hunter's D4) |
//!
//! Every class above is named whatever its case ([`finder_class`]; the Shadow Hunter's step SH2).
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
use trove_content::tables::{CANDIDATE_TYPES, CHUNK_ENTITY, Filter, Finder, HAS_TAG, MeleeShape};
use trove_content::tables::{HAS_COMPONENT, PREVENT_FILTER_TAG, SERVER_ENTITY, TagOwner};
use trove_content::tables::{component_named, finder_class};

use super::{Target, UNTURNED, cells, root_of};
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

/// The filter class of the candidates hostile to the caster (FACT, the install; INFERRED its
/// meaning).
pub const HOSTILE: &str = "Hostile";

/// The filter class of the candidates the caster can hurt: in troved those hostile to it, a
/// player caster's live mobs, PvP foes and the props its hits take (`Sim::takes_hits`), a mob
/// caster's players (FACT, the install; INFERRED its meaning, ours that troved keeps no foe the
/// caster cannot hurt).
pub const HURTABLE: &str = "Hurtable";

/// The filter class of the candidates hostile to the caster and hurtable by it (FACT, the install:
/// the Shadow Seekers' gate; INFERRED its meaning, the Shadow Hunter's D8).
pub const HOSTILE_VALID_TARGET: &str = "hostilevalidtarget";

/// The filter class of the candidates on the caster's side (FACT, the install: the knight's;
/// INFERRED its meaning).
pub const FRIENDLY: &str = "Friendly";

/// The filter class of the caster's owner (FACT `FUN_1406c29c0`; the install: a boomerang's catch).
pub const IS_OWNER: &str = "IsOwner";

/// The sort class that shuffles the candidates (FACT, the install: The Big Chill's).
pub const RANDOM: &str = "Random";

/// The sort class that keeps the candidates' order (FACT, the install: the knight's).
pub const NONE: &str = "None";

/// The sort class that orders the candidates by their world entity type (FACT, the install: the
/// Solarion gem's finder).
pub const ENTITY_TYPE: &str = "EntityType";

/// Whom a finder's source leaves out (module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Leaves {
    /// The caster and the player or mob that cast its chain (ours).
    Chain,
    /// A 0x108 fire's: its holder, the caster, alone, or no one when its s2.f4 keeps it (FACT
    /// `FUN_1405fc500`).
    Holder { kept: bool },
}

/// The entities `finder` picks about `caster`, a player, a mob or an ability entity of `sim`'s
/// instance, at `now` (module docs), in the finder's order; none for a caster the instance does
/// not hold. A random sort rolls the instance's own dice (`Sim::dice`).
pub(crate) fn find(
    sim: &mut Sim,
    caster: EntityId,
    finder: &Finder,
    now: Instant,
) -> Vec<EntityId> {
    find_leaving(sim, caster, finder, Leaves::Chain, now)
}

/// [`find`], its source leaving out `leaves`.
pub(crate) fn find_leaving(
    sim: &mut Sim,
    caster: EntityId,
    finder: &Finder,
    leaves: Leaves,
    now: Instant,
) -> Vec<EntityId> {
    let mut found = candidates(sim, caster, finder, leaves, now);
    let sort = finder_class(&finder.sort);
    match sort {
        Some(RANDOM) => shuffle(&mut found, &mut sim.dice),
        Some(ENTITY_TYPE) => {
            let [player, creature] = CANDIDATE_TYPES;
            let kind = |id: &EntityId| match id {
                id if sim.ents.session.contains_key(id) => player,
                id if sim.ents.marker.contains_key(id) => SERVER_ENTITY,
                id if sim.is_body(*id) => CHUNK_ENTITY,
                _ => creature,
            };
            let types = &finder.sort_types;
            let place = |id: &EntityId| types.iter().position(|&listed| listed == kind(id));
            found.sort_by_key(|id| place(id).unwrap_or(usize::MAX));
        }
        Some(NONE) => {}
        _ if finder.sort.is_empty() => {}
        _ => debug!(
            sort = %finder.sort,
            "a finder's sort the engine does not run; kept in order"
        ),
    }
    // An owner-tested one takes all it finds (the Tomb Raiser's D14), a random one of a negative
    // count as many as it says (the Shadow Hunter's D4).
    let count = match finder.count {
        count if count < 0 && sort == Some(RANDOM) => count.saturating_neg(),
        count => count,
    };
    match usize::try_from(count) {
        Ok(count) if count > 0 && !finder.owned() => found.truncate(count),
        _ => {}
    }
    found
}

/// Whether `finder` finds anyone about `caster` at `now`: a `finder` gate's draw (module docs;
/// Shadow Titans step DN5).
pub(crate) fn finds(sim: &Sim, caster: EntityId, finder: &Finder, now: Instant) -> bool {
    !candidates(sim, caster, finder, Leaves::Chain, now).is_empty()
}

/// The candidates of `finder` about `caster` that pass its filter, in the source's order (module
/// docs).
fn candidates(
    sim: &Sim,
    caster: EntityId,
    finder: &Finder,
    leaves: Leaves,
    now: Instant,
) -> Vec<EntityId> {
    let source = finder_class(&finder.source);
    let physics = source == Some(PHYSICS);
    if source != Some(CHUNK) && !physics {
        debug!(source = %finder.source, "a finder's source the engine does not run; none found");
        return Vec::new();
    }
    let Some(at) = sim.at(caster, now) else {
        return Vec::new();
    };
    // A shape of kind 0 takes the players anywhere through a `Chunk`'s f1, else no one (module
    // docs).
    if finder.shapeless() {
        return Vec::new();
    }
    let yaw = sim.yaw(caster).unwrap_or(0.0);
    let placed = (finder.shape.filter(|_| physics)).map(|shape| {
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
    let by = Searcher {
        id: caster,
        owner: sim.ents.owner.get(&caster).copied(),
    };
    let owner = by.owner.unwrap_or(caster);
    let takes = |kinds: &[i64]| physics || finder.types.iter().any(|kind| kinds.contains(kind));
    let mut targets = match leaves {
        _ if !takes(&CANDIDATE_TYPES) => Vec::new(),
        Leaves::Chain => sim.targets(caster, now),
        Leaves::Holder { kept } => sim.targets_but(caster, (!kept).then_some(caster), now),
    };
    // For its type 39 the live bodies and fuses, a fuse its 44 took once (module docs).
    if takes(&[CHUNK_ENTITY]) && !physics {
        let root = root_of(&sim.ents, caster);
        let out = match leaves {
            Leaves::Chain => [Some(caster), Some(root)],
            Leaves::Holder { kept } => [(!kept).then_some(caster), None],
        };
        let bodies: Vec<Target> = (sim.ents.spawned.keys().copied())
            .filter(|&id| sim.is_body(id) && !out.contains(&Some(id)))
            .filter(|&id| targets.iter().all(|target| target.entity != id))
            .filter_map(|id| Some(sim.target(id, sim.ents.place.get(&id)?.at, root, now)))
            .collect();
        targets.extend(bodies);
    }
    let left = leaves == Leaves::Holder { kept: false } && owner == caster;
    let names_owner =
        (finder.filter.nodes().iter()).any(|node| finder_class(node.name()) == Some(IS_OWNER));
    if names_owner && !left && targets.iter().all(|target| target.entity != owner) {
        targets.extend(sim.own_target(owner, now));
    }
    let found = targets
        .into_iter()
        .filter(|target| match (&placed, finder.shape) {
            (Some(reach), _) => touches(reach, at, yaw, target),
            (None, Some(shape)) => meets(shape, at, yaw, target),
            (None, None) => sim.ents.session.contains_key(&target.entity),
        })
        .filter(|target| passes(&finder.filter, sim, target, by))
        .map(|target| target.entity);
    // The stationary targets in the shape's box about the source, edge in (module docs).
    let centre: [f32; 3] = cells::turned(finder.offset, yaw);
    let half = match finder.shape {
        Some(MeleeShape::Box { size }) => size.map(|axis| axis / 2.0),
        other => [other.map_or(-1.0, |shape| shape.extent()); 3],
    };
    let inside = |id: &EntityId| {
        let spot = sim.at(*id, now).unwrap_or([f32::MAX; 3]);
        (0..3).all(|k| (spot[k] - at[k] - centre[k]).abs() <= half[k])
    };
    let taken = takes(&[SERVER_ENTITY]) && !physics;
    let marks = sim.ents.marker.keys().filter(|id| taken && inside(id));
    // A stationary target passes `HasTag` alone (module docs).
    let marks = marks.filter(|&&id| marked(&finder.filter, sim, id));
    found.chain(marks.copied()).collect()
}

/// The entity a finder searches about, and its owner (FACT `FUN_1406c5b10`'s third argument).
#[derive(Clone, Copy)]
struct Searcher {
    id: EntityId,
    owner: Option<EntityId>,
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

/// Whether `target` passes `filter`, searched for by `by` (module docs).
fn passes(filter: &Filter, sim: &Sim, target: &Target, by: Searcher) -> bool {
    let (name, tag, owner) = match filter {
        Filter::Set { all: true, members } => {
            return members.iter().all(|member| passes(member, sim, target, by));
        }
        Filter::Set {
            all: false,
            members,
        } => {
            return members.iter().any(|member| passes(member, sim, target, by));
        }
        Filter::Class { name, tag, owner } => (name.as_str(), tag, *owner),
    };
    let id = target.entity;
    match finder_class(name) {
        // No filter passes every one.
        _ if name.is_empty() => true,
        // Ours: troved keeps no target its foe cannot hurt, so what is hostile is hurtable.
        Some(HOSTILE | HURTABLE | HOSTILE_VALID_TARGET) => target.hostile,
        Some(FRIENDLY) => !target.hostile,
        Some(IS_OWNER) => id == by.owner.unwrap_or(by.id),
        Some(class @ (HAS_TAG | HAS_COMPONENT)) => {
            let own = sim.ents.owner.get(&id).copied();
            let owned = match owner {
                TagOwner::Any => true,
                TagOwner::Searcher => own == Some(by.id),
                TagOwner::Shared => own.is_some() && own == by.owner,
            };
            let holds = if class == HAS_TAG {
                sim.holds_tag(id, tag)
            } else {
                let spawned = sim.ents.spawned.get(&id);
                let prefab = spawned.and_then(|spawned| sim.content.prefabs.get(&spawned.prefab));
                (component_named(tag).zip(prefab)).is_some_and(|(kind, prefab)| prefab.has(kind))
            };
            owned && holds
        }
        // A player, a mob or a minion holds tags (ours, for its 0xD4).
        Some(PREVENT_FILTER_TAG) => {
            let ents = &sim.ents;
            let tagged = ents.session.contains_key(&id)
                || ents.brain.contains_key(&id)
                || ents.minion.contains_key(&id);
            tagged && !sim.holds_tag(id, tag)
        }
        _ => {
            debug!(
                class = name,
                "a finder's filter the engine does not run; it passes none"
            );
            false
        }
    }
}

/// Whether the stationary target `id` passes `filter`: through its `HasTag`s of no owner test
/// alone (module docs).
fn marked(filter: &Filter, sim: &Sim, id: EntityId) -> bool {
    match filter {
        Filter::Set { all: true, members } => members.iter().all(|m| marked(m, sim, id)),
        Filter::Set {
            all: false,
            members,
        } => members.iter().any(|m| marked(m, sim, id)),
        Filter::Class { name, tag, owner } => {
            let has_tag = finder_class(name) == Some(HAS_TAG);
            let tagged = has_tag && *owner == TagOwner::Any && sim.holds_tag(id, tag);
            name.is_empty() || tagged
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

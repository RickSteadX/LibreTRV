//! The entity finder 0x1B0: the targets an ability or an effect picks about its caster
//! (docs/research/abilities-icemage.md, "the note" below, section
//! 4.3). It is no kin of [`crate::finder`], which finds items by name for admins.
//!
//! FACT, the authority's code (`FUN_1406c6ce0` → `FUN_1406c6350`): candidates come from the
//! finder's source within its shape about the caster, pass its filter, are sorted by its sort and
//! cut to its count, f0 (+0x68). The Big Chill's: the source `Chunk` within radius 6, the filter
//! `SetAll` of `Hostile` and `Hurtable`, the sort `Random`, 5 kept (FACT, the install); the
//! knight's `shield_heal_redirect_spawner`: `Chunk` within radius 8, `Friendly`, `None`, f0 −4
//! (FACT, the install). [`libretrv_content::tables::Finder`] holds those fields. The parts:
//! - Source [`CHUNK`]: for its world types players or creatures, the live mobs, the players alive
//!   and done loading, and for a player's chain the props its hits take (`Sim::takes_hits`), never
//!   the caster nor, for an ability entity, the player or mob that cast its chain, for a 0x108's
//!   fire never its holder (`Leaves`); for [`IS_OWNER`] the caster's owner, whose bodies meet the
//!   shape about the caster's feet, turned by its facing; for its type 39 the live bodies and fuses
//!   on either side by id, a fuse its 44 took once (ours); for its type 40 the stationary targets
//!   in the shape's box, axis-aligned, its edge in; with f1, its type 0 and a shape of kind 0, the
//!   players anywhere in the instance, else for kind 0 none.
//!   FACT the source class, its types (39 `ChunkEntity`) and the box (`FUN_1406c80e0`,
//!   `FUN_1407f2e90`, `FUN_1408b94c0`), the 0x108's leaving out (`FUN_1405fc500`), and that f1
//!   takes type 0 whatever the shape (FACT `FUN_1406c80e0`); INFERRED that its list is the players;
//!   INFERRED the shape a sphere for the KShape f0 1 (the note's section 2.1); ours the bodies.
//!   A finder of allies ([`Finder::finds_allies`]) taking type 44 takes the players' followers
//!   too, owned by their players, which pass a `HasTag` or `HasComponent` alone, so no ally is
//!   hit or healed (ours: Ally Up's, the owner's decision 12 that allies never fight).
//! - Source [`PHYSICS`]: the same, whose bodies meet the shape at the caster's posed bone
//!   (`Sim::anchor`), else at its feet; the source's groups and mask are not read (128 and 1038 in
//!   each of the install's, which meet a player's body and a mob's); FACT the place, the turn and
//!   the gather (`FUN_1406c6fb0`, `FUN_1406c7050`, `FUN_1406c70e0`, `FUN_1406c7280`).
//! - Filter: `SetAll` and `SetAny` sets (`0x1406c2c40`, `0x1406c2b80`), [`HOSTILE`], [`FRIENDLY`],
//!   [`HURTABLE`], [`HOSTILE_VALID_TARGET`], [`IS_OWNER`] the caster's owner, or the caster without
//!   one (FACT `FUN_1406c29c0`), `HasTag` (FACT `FUN_1406c5b10`), `HasComponent`
//!   ([`libretrv_content::tables::COMPONENT_NAMES`]; FACT `FUN_1406c5a40`) and `preventfiltertag`
//!   (FACT `0x1406c2960`); a stationary target passes only `HasTag` of no owner test, and no
//!   filter passes every one. FACT the class names and the tag tests; INFERRED the other classes'
//!   meaning, ours the sides.
//! - Sort: [`RANDOM`] with the instance's dice ([`crate::combat`]), [`NONE`] the source's order,
//!   [`ENTITY_TYPE`] by the world entity type's place in its list (a player 0, a body or fuse 39, a
//!   stationary target 40, any other 44; FACT `EntityType`'s comparator `0x1406c9e20`, a stable
//!   merge, −1 for a type not listed).
//! - Count: f0 after the filter and sort, every candidate for another f0 of 0 or below (FACT f0
//!   (+0x68), the cut's place and 0, `FUN_1406c6350`); every candidate for an owner test, −f0 for
//!   a negative f0 under [`RANDOM`] (ours on OBSERVED). Every class is named whatever its case ([`finder_class`]).
//!
//! A stationary target ([`STATIONARY_TARGET`], world type 40) is a server entity no client is told
//! of ([`crate::dungeons::PlacedDungeon::stationary_targets`]; ours). `hostile_in` is the same
//! search for a 0x108 without a finder (FACT `FUN_1405fc160`, `FUN_1406c2360`) and a 0x244's pulse.
//! No position goes to a log.

use std::sync::Arc;
use std::time::Instant;

use libretrv_content::tables::{
    CANDIDATE_TYPES, CHUNK_ENTITY, Filter, Finder, HAS_TAG, MeleeShape,
};
use libretrv_content::tables::{HAS_COMPONENT, PREVENT_FILTER_TAG, SERVER_ENTITY, TagOwner};
use libretrv_content::tables::{component_named, finder_class};
use tracing::debug;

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

/// The filter class of the candidates the caster can hurt: in trvd those hostile to it, a
/// player caster's live mobs, PvP foes and the props its hits take (`Sim::takes_hits`), a mob
/// caster's players (FACT, the install; INFERRED its meaning, ours that trvd keeps no foe the
/// caster cannot hurt).
pub const HURTABLE: &str = "Hurtable";

/// The filter class of the candidates hostile to the caster and hurtable by it (FACT, the install:
/// the Shadow Seekers' gate; INFERRED its meaning).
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
    // An owner-tested one takes all it finds, a random one of a negative count as many as it says.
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

/// Whether `finder` finds anyone about `caster` at `now`: a `finder` gate's draw (module docs).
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
    // A finder of allies takes the followers as creatures, never hostile (module docs).
    if finder.finds_allies() && takes(&CANDIDATE_TYPES[1..]) {
        let root = root_of(&sim.ents, caster);
        let allies: Vec<Target> = (sim.ents.ally.keys().copied())
            .filter(|&id| targets.iter().all(|target| target.entity != id))
            .filter_map(|id| Some(sim.target(id, sim.at(id, now)?, root, now)))
            .map(|ally| Target {
                hostile: false,
                ..ally
            })
            .collect();
        targets.extend(allies);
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
            (Some(reach), _) => target.reached(reach, at, Some(yaw)),
            (None, Some(shape)) => meets(shape, at, yaw, target),
            (None, None) => sim.ents.session.contains_key(&target.entity),
        })
        .filter(|target| passes(&finder.filter, sim, target, by))
        .map(|target| target.entity);
    // The stationary targets in the shape's box about the source, edge in (module docs).
    let centre = cells::turned(finder.offset, yaw);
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
    let ally = sim.ents.ally.contains_key(&id);
    match finder_class(name) {
        // No filter passes every one.
        _ if name.is_empty() => true,
        // An ally passes a tag or component test alone (module docs).
        class if ally && !matches!(class, Some(HAS_TAG | HAS_COMPONENT)) => false,
        // Ours: trvd keeps no target its foe cannot hurt, so what is hostile is hurtable.
        Some(HOSTILE | HURTABLE | HOSTILE_VALID_TARGET) => target.hostile,
        Some(FRIENDLY) => !target.hostile,
        Some(IS_OWNER) => id == by.owner.unwrap_or(by.id),
        Some(class @ (HAS_TAG | HAS_COMPONENT)) => {
            let own = (sim.ents.owner.get(&id).copied()).or_else(|| sim.ally_owner(id));
            let owned = match owner {
                TagOwner::Any => true,
                TagOwner::Searcher => own == Some(by.id),
                TagOwner::Shared => own.is_some() && own == by.owner,
            };
            let holds = if class == HAS_TAG {
                sim.holds_tag(id, tag)
            } else {
                let prefab = sim.prefab_of(id);
                (component_named(tag).zip(prefab)).is_some_and(|(kind, prefab)| prefab.has(kind))
            };
            owned && holds
        }
        // A cave critter's `null` passes every one (G7c).
        _ if crate::geode::behaviours::passes_all(sim, name) => true,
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
        let pick = (dice.roll() % (last as u64 + 1)) as usize;
        found.swap(last, pick);
    }
}

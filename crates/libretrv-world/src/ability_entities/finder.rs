//! The entity finder 0x1B0: the targets an ability or an effect picks about its caster.
//! It is no kin of [`crate::finder`], which finds items by name for admins.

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

/// The source class that finds candidates in the finder's shape about the caster (the
/// install: every class ability's 0x1B0).
pub const CHUNK: &str = "Chunk";

/// The source class that finds candidates whose physics bodies meet the finder's shape at the
/// caster's bone (the install: the Dreadnought's shaped hits).
pub const PHYSICS: &str = "Physics";

/// A stationary target's one tag, which the Dreadnought's finders look for (an exe string,
/// read by `FUN_14077a720` alone).
pub const STATIONARY_TARGET: &str = "stationarytarget";

/// The filter class of the candidates hostile to the caster. Its meaning is a guess.
pub const HOSTILE: &str = "Hostile";

/// The filter class of the candidates the caster can hurt; its meaning is a guess. In trvd
/// those are the ones hostile to it. For a player caster that's its live mobs, PvP foes and
/// the props its hits take (`Sim::takes_hits`). For a mob caster it's the players. By design
/// trvd keeps no foe the caster can't hurt.
pub const HURTABLE: &str = "Hurtable";

/// The filter class of the candidates hostile to the caster and hurtable by it (the Shadow
/// Seekers' gate). Its meaning is a guess.
pub const HOSTILE_VALID_TARGET: &str = "hostilevalidtarget";

/// The filter class of the candidates on the caster's side (the knight's). Its meaning is a
/// guess.
pub const FRIENDLY: &str = "Friendly";

/// The filter class of the caster's owner (`FUN_1406c29c0`; the install: a boomerang's catch).
pub const IS_OWNER: &str = "IsOwner";

/// The sort class that shuffles the candidates (the install: The Big Chill's).
pub const RANDOM: &str = "Random";

/// The sort class that keeps the candidates' order (the install: the knight's).
pub const NONE: &str = "None";

/// The sort class that orders the candidates by their world entity type (the install: the
/// Solarion gem's finder).
pub const ENTITY_TYPE: &str = "EntityType";

/// Whom a finder's source leaves out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Leaves {
    /// The caster and the player or mob that cast its chain.
    Chain,
    /// A 0x108 fire's: its holder, the caster, alone, or no one when its s2.f4 keeps it
    /// (`FUN_1405fc500`).
    Holder { kept: bool },
}

/// The entities `finder` picks about `caster`, a player, a mob or an ability entity of `sim`'s
/// instance, at `now`, in the finder's order; none for a caster the instance does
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

/// Whether `finder` finds anyone about `caster` at `now`: a `finder` gate's draw.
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
    // For its type 39 the live bodies and fuses, a fuse its 44 took once.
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
    // A finder of allies takes the followers as creatures, never hostile.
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
    // The stationary targets in the shape's box about the source, edge in.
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
    // A stationary target passes `HasTag` alone.
    let marks = marks.filter(|&&id| marked(&finder.filter, sim, id));
    found.chain(marks.copied()).collect()
}

/// The entity a finder searches about, and its owner (`FUN_1406c5b10`'s third argument).
#[derive(Clone, Copy)]
struct Searcher {
    id: EntityId,
    owner: Option<EntityId>,
}

/// The entities hostile to `holder` that `shape` about it, or at `anchor` in its frame, meets at
/// `now`; none for a holder the instance does not hold.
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

/// Whether `target`'s body meets `shape` about feet at `at`, facing `yaw`.
fn meets(shape: MeleeShape, at: [f32; 3], yaw: f32, target: &Target) -> bool {
    let reach = MeleeReach {
        shape,
        on_bone: false,
        sweep: None,
    };
    target.reached(&reach, at, Some(yaw))
}

/// Whether `target` passes `filter`, searched for by `by`.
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
        // An ally passes a tag or component test alone.
        class if ally && !matches!(class, Some(HAS_TAG | HAS_COMPONENT)) => false,
        // By design trvd keeps no target its foe cannot hurt, so what is hostile is hurtable.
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
        // A cave critter's `null` passes every one.
        _ if crate::geode::behaviours::passes_all(sim, name) => true,
        // A player, a mob or a minion holds tags (for its 0xD4).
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
/// alone.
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

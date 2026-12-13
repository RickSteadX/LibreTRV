//! The companion in a cave and its follower NPC (G8b, plan §2 G8b). data/geode/companion.yaml
//! holds its numbers ([`CompanionData`]); each companion's NPC and its node effects' module values
//! are the install's ([`CompanionContent`]), its level mods and node effects its upgrades'
//! (`WorldContent::suit`), each node effect a 0x108 whose child and period its prefab gives.
//!
//! - **Rows.** The item in 0x3AA's companion slot (`slot_type`, loadout.yaml's `equipped`) gives,
//!   while its player explores a cave, rows on its sheet ([`Source::Companion`]): its tree root's
//!   and its unlocked nodes' `stats`, in node order (level_01's {36 +300 f5 20}), then each node
//!   effect's 0x110 child's mods (mining_02_effect's {14 ×1.15 f5 16}), never as an effect
//!   (OBSERVED entry 150 and 151, companions-eggs §2). They go on at the join, before the entry,
//!   G.A.S. full at the new maximum, and at a swap in the loadout's answer (G8a), where G.A.S. is
//!   rescaled (`super::explorer::restated`).
//! - **Node effects.** Each node effect is a spawner: its child goes on every `period` (2.0 s),
//!   the first a period after the follower came, never at a choice (OBSERVED gap-2-11 §6: the
//!   triad 218, 136, 453 every 2.0 s). A 0x110 child is its rows, and its `ResetActivationTime`
//!   of an id of its own (136); any other the engine puts on its player at the join, with its
//!   follower (told in 0x102 for `told` kinds, the 0x38A boots', which the official entry's 0x102
//!   holds, OBSERVED entry.md §7.5; else as the server's own, the 0x1B4 intercept), and refreshes
//!   at each fire, its `ResetActivationTime` (with its 0x102 patch when told). A 0x38A
//!   child's values also go on its module's 0x382 entries after the module's own
//!   (`module_values`, loadout's patches; OBSERVED gap-2-11 §4: qubrik out takes the jump
//!   thruster's key 2). Ours: the spawner's finder (a friend within a chunk, at random) is not
//!   run; the child goes on the holder alone.
//! - **The follower.** At the join its NPC (its item's 0x378 f0) comes beside its player, an ally
//!   that follows it (`crate::allies`). Its player is told it in the asset form with no cell and no
//!   place (OBSERVED entry.md §2), its first update with it (0x26 f1 `entry_ground`), in a frame of
//!   their own after `WORLD_READY` and before the entry frame (OBSERVED companions-eggs §3, A1 fr 48
//!   against LPL's 51; trvd's game connection sends them so, [`split_entry_spawn`]), its
//!   next state `next.after_ms` on, its place `place_ms` on. The others whose column view holds it see it
//!   (`audience: in_range`, owner question 10; OBSERVED gap-1-12 §6), in the asset form with its
//!   place and cell, when it comes and as it comes into their view (`instance::sight::columns`);
//!   `audience: owner` shows it to its player alone. The entry's own entity names it in its item's
//!   0x378 f1 ([`entry_named`]; OBSERVED entry.md §6, 20524 in C2).
//! - **The swap.** A rebind whose companion slot holds another item (G8a's answer, near Pell): the
//!   new NPC's spawn where the old stood, in the asset form with its cell, the old one's removal,
//!   the new one's first update (0x26 f1 `swap_ground`), the children that changed off and on,
//!   all before the answer; after it, the item's 0x378 f1 the new NPC (OBSERVED A1, 4 swaps; the
//!   old item comes back as its prefab makes it, f1 0).
//! - **The leave.** A transfer tells its player its follower gone with the rest, in the frame after
//!   `WORLD_TRANSFER` (`Instance::view_left`); the leave takes it away, told to those shown it.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::binfab::{self, Object, Value};
use libretrv_content::tables::{EffectDetail, Modifier, STAT_EFFECT_COMPONENT, prefab_key};
use serde::Deserialize;

use super::loadout::UpgradeValue;
use crate::content::WorldContent;
use crate::delves::events::Part;
use crate::effects::{EffectMap, Via};
use crate::entities::Entities;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::instance::{Instance, Player};
use crate::inventory::{ContainerKind, Inventory, Item};
use crate::stats::{Source, StatChange};

/// The item component naming a companion's NPC, s0 f0 its prefab, f1 its entity (FACT, index 444).
const NPC_COMPONENT: u64 = 0x378;
/// The module effect: s1 f0 its values, f1 its module (FACT, index 453).
const MODULE_EFFECT_COMPONENT: u64 = 0x38A;

/// data/geode/companion.yaml (module docs; each value's mark is the file's).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompanionData {
    /// Where its values come from.
    pub src: String,
    /// The companions' slot type; its 0x3AA slot is loadout.yaml's `equipped`.
    pub slot_type: i64,
    /// The folder of the companion items.
    pub items: String,
    /// The folder of the node effects' children.
    pub effects: String,
    /// The child kinds told in 0x102.
    pub told: Vec<u64>,
    /// Who sees a follower.
    pub audience: Audience,
    /// A follower's 0x0E f0 at its spawn.
    pub base_stats: BTreeMap<u64, f32>,
    /// Its 0x0A f11 at its spawn.
    pub rigid: i64,
    /// Its states, by key.
    pub states: BTreeMap<u64, String>,
    /// Its first update.
    pub first: FirstUpdate,
    /// Its next state.
    pub next: NextState,
    /// How long after an entry spawn its place goes.
    pub place_ms: u64,
}

/// Who sees a follower (companion.yaml `audience`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Audience {
    /// Its player, and the others whose column view holds it.
    #[default]
    InRange,
    /// Its player alone.
    Owner,
}

/// A follower's first update (companion.yaml `first`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FirstUpdate {
    /// 0x26 f1 after the entry spawn.
    pub entry_ground: i64,
    /// 0x26 f1 after any other.
    pub swap_ground: i64,
    /// 0x9E f0.
    pub state: i64,
}

/// A follower's next state (companion.yaml `next`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NextState {
    /// How long after its spawn.
    pub after_ms: u64,
    /// 0x9E f0.
    pub state: i64,
}

fn data() -> &'static CompanionData {
    &super::GeodeData::builtin().companion
}

/// The install's companions (module docs).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CompanionContent {
    /// Each companion item's NPC prefab, its 0x378 s0 f0, by the item's prefab.
    pub npcs: BTreeMap<String, String>,
    /// Each 0x38A effect's module and values, by the effect's prefab.
    pub module_mods: BTreeMap<String, ModuleMods>,
}

/// A 0x38A effect's s1: the module it names and the values it adds to its 0x382 entries.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModuleMods {
    /// f1: the module's prefab.
    pub module: String,
    /// f0: its values.
    pub values: Vec<UpgradeValue>,
}

/// [`CompanionContent`] from `install`'s `items` and `effects` folders; what does not read is
/// left out.
pub(crate) fn read_content(install: &libretrv_content::Install) -> CompanionContent {
    let data = data();
    let mut content = CompanionContent::default();
    let read = |dir: &str, each: &mut dyn FnMut(String, &[u8])| {
        let pattern = format!("{dir}/*.binfab");
        let Ok(entries) = install.entries(&pattern) else {
            return;
        };
        for (entry, bytes) in install.scan(entries) {
            if let Ok(bytes) = bytes {
                each(prefab_key(entry.path()), &bytes);
            }
        }
    };
    read(&data.items, &mut |key, bytes| {
        let sections = sections_of(bytes, NPC_COMPONENT);
        let npc = sections.first().and_then(|section| section.str(0));
        if let Some(npc) = npc.filter(|npc| !npc.is_empty()) {
            content.npcs.insert(key, prefab_key(npc));
        }
    });
    read(&data.effects, &mut |key, bytes| {
        let sections = sections_of(bytes, MODULE_EFFECT_COMPONENT);
        let Some(mods) = sections.get(1) else {
            return;
        };
        let list = mods.items(0).unwrap_or_default();
        let objects = list.iter().filter_map(|item| item.as_sections()?.first());
        let values = objects.map(|value| UpgradeValue {
            name: value.str(0).unwrap_or_default().to_owned(),
            op: value.get(1).and_then(Value::as_zigzag).unwrap_or(-1),
            amount: value.get(2).and_then(Value::as_f32).unwrap_or_default(),
        });
        let module = prefab_key(mods.str(1).unwrap_or_default());
        let values = values.collect();
        content
            .module_mods
            .insert(key, ModuleMods { module, values });
    });
    content
}

/// The sections of the component `kind` of the entity prefab `bytes`; none without it.
fn sections_of(bytes: &[u8], kind: u64) -> Vec<Object<'_>> {
    let binfab::Binfab::Entity { components, .. } = binfab::parse(bytes) else {
        return Vec::new();
    };
    let found = components.iter().find(|component| component.kind == kind);
    found.map_or_else(Vec::new, |component| component.parse().sections)
}

/// A companion's follower NPC, the entity store `companion_follower`: whose it is, the item it
/// follows from, its node effects' spawners, what it still sends. Its default is session 0's
/// of item 0, with nothing to do.
#[derive(Debug, Clone, PartialEq)]
pub struct Follower {
    /// Its player.
    pub(crate) owner: SessionId,
    /// The companion item.
    pub(crate) item: EntityId,
    /// Its node effects' spawners, in node order.
    spawners: Vec<Spawner>,
    /// Its updates still to go, each with when.
    due: Vec<(Instant, Due)>,
    /// Whether its player was dressed: its item's 0x378 f1 told, its children on.
    named: bool,
}

impl Default for Follower {
    fn default() -> Self {
        Self {
            owner: SessionId(0),
            item: EntityId(0),
            spawners: Vec::new(),
            due: Vec::new(),
            named: false,
        }
    }
}

/// One node effect's spawner: its child, the child's kind, its period and next fire, and for a
/// 0x110 child the id its `ResetActivationTime` names.
#[derive(Debug, Clone, PartialEq)]
struct Spawner {
    child: String,
    component: u64,
    period: Duration,
    next: Instant,
    own: Option<EntityId>,
}

/// A follower's update still to go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Due {
    /// Its next state.
    State,
    /// Its place.
    Place,
}

/// A follower's own wire item (module docs).
#[derive(Debug, Clone, PartialEq)]
pub enum CompanionEvent {
    /// Its spawn, in `form`.
    Spawned {
        /// The follower.
        follower: EntityId,
        /// Its player's entity, 0x0C f0.
        owner: EntityId,
        /// Its NPC prefab.
        npc: String,
        /// Its form.
        form: Form,
    },
    /// Its first update: 0x58 f0 8, 0x26 f1 `ground`, the npcmovement slow, 0x9E f0 `state`.
    First {
        /// The follower.
        follower: EntityId,
        /// 0x26 f1.
        ground: i64,
        /// 0x9E f0.
        state: i64,
    },
    /// Its state: 0x9E f0.
    State {
        /// The follower.
        follower: EntityId,
        /// 0x9E f0.
        state: i64,
    },
    /// Its place: 0x2E f0.
    Placed {
        /// The follower.
        follower: EntityId,
        /// Where it stands.
        at: [f32; 3],
    },
    /// The companion item in its player's 0x3AA `slot` (of `size`) names its NPC: 0x378 f1.
    Named {
        /// The player entity.
        player: EntityId,
        /// The item's slot in 0x3AA.
        slot: usize,
        /// 0x3AA's size, for its delta's count.
        size: usize,
        /// The NPC.
        npc: EntityId,
    },
}

/// A follower spawn's form.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Form {
    /// The entry's: no place, no cell, its home 0 (OBSERVED entry.md §2).
    Entry,
    /// Any other: its place, its home's block and its cell.
    At([f32; 3]),
}

/// The 0x3AA companion slot, loadout.yaml's `equipped` of `slot_type`.
fn slot() -> Option<usize> {
    let equipped = &super::GeodeData::builtin().loadout.equipped;
    equipped.get(&data().slot_type).copied()
}

/// The companion item `inventory` holds in its 0x3AA slot.
fn held(inventory: &Inventory) -> Option<&Item> {
    let container = inventory.container(ContainerKind::Modules)?;
    Some(&container.get(slot()?)?.item)
}

/// A node effect's child: its prefab, kind and spawner period.
struct Child {
    path: String,
    component: u64,
    period: f64,
}

/// The child of the node effect `path`, a 0x108 spawner; `None` for another or a missing one.
fn child_of(content: &WorldContent, path: &str) -> Option<Child> {
    let spawner = content.prefabs.get(path)?;
    let EffectDetail::Pulse(pulse) = &spawner.effect.as_ref()?.detail else {
        return None;
    };
    let child = content.prefabs.get(&pulse.applies.effect)?;
    Some(Child {
        path: pulse.applies.effect.clone(),
        component: child.effect.as_ref()?.component,
        period: pulse.period,
    })
}

/// What `item` gives (module docs): its rows, then its node effects' children, in node order.
fn gives(content: &WorldContent, item: &Item) -> (Vec<Modifier>, Vec<Child>) {
    let def = content.items.get(&item.prefab);
    let tree = def.and_then(|def| def.upgrade_tree.as_deref());
    let root = tree.and_then(|tree| content.upgrade_trees.get(tree));
    let root = root.map(|tree| tree.root.clone());
    let nodes = root.into_iter().chain(item.data.upgrades().iter().cloned());
    let (mut rows, mut children) = (Vec::new(), Vec::new());
    for node in nodes {
        let Some(grant) = content.suit.grants.get(&node) else {
            continue;
        };
        rows.extend(grant.stats.iter().cloned());
        for child in grant
            .effects
            .iter()
            .filter_map(|path| child_of(content, path))
        {
            let detail = content.prefabs.get(&child.path);
            let detail = detail.and_then(|prefab| Some(&prefab.effect.as_ref()?.detail));
            if let (STAT_EFFECT_COMPONENT, Some(EffectDetail::Stats(stats))) =
                (child.component, detail)
            {
                rows.extend(stats.modifiers.iter().cloned());
            }
            children.push(child);
        }
    }
    (rows, children)
}

/// The rows of `player`'s companion on its sheet ([`Source::Companion`]): what changed.
pub(crate) fn restat(player: &mut Player, content: &WorldContent) -> StatChange {
    let rows = held(&player.inventory).map(|item| gives(content, item).0);
    player
        .stats
        .set(Source::Companion, rows.unwrap_or_default())
}

/// The values the 0x38A children of `inventory`'s companion add to their modules' 0x382
/// entries, each with its module's prefab, in node order (module docs).
pub(crate) fn module_values(
    inventory: &Inventory,
    content: &WorldContent,
) -> Vec<(String, UpgradeValue)> {
    let Some(item) = held(inventory) else {
        return Vec::new();
    };
    let children = gives(content, item).1;
    let mods = children
        .iter()
        .filter_map(|child| content.companions.module_mods.get(&child.path));
    let each = |mods: &ModuleMods| {
        let module = &mods.module;
        let values = mods.values.iter();
        values
            .map(|value| (module.clone(), value.clone()))
            .collect::<Vec<_>>()
    };
    mods.flat_map(each).collect()
}

/// Whether `id` is a cave follower that `session`'s player does not see: another's under
/// `audience: owner`.
pub(crate) fn hidden_from(ents: &Entities, id: EntityId, session: SessionId) -> bool {
    let follower = ents.companion_follower.get(&id);
    follower.is_some_and(|f| data().audience == Audience::Owner && f.owner != session)
}

/// The followers of `session`'s player, in id order.
fn followers_of(instance: &Instance, session: SessionId) -> Vec<EntityId> {
    let followers = instance.sim.ents.companion_follower.iter();
    let mine = followers.filter(|(_, follower)| follower.owner == session);
    mine.map(|(&id, _)| id).collect()
}

/// The children of `children` the engine holds: all but a 0x110's.
fn held_children(children: impl IntoIterator<Item = (String, u64)>) -> Vec<(String, u64)> {
    let held = children.into_iter();
    held.filter(|&(_, component)| component != STAT_EFFECT_COMPONENT)
        .collect()
}

/// `paths` put on `entity` at `now` (module docs): told for a `told` kind, else the server's own.
fn put_on(
    instance: &mut Instance,
    entity: EntityId,
    paths: &[(String, u64)],
    now: Instant,
) -> Vec<Outgoing> {
    let mut events = Vec::new();
    for (path, component) in paths {
        let via = if data().told.contains(component) {
            Via::Applier
        } else {
            Via::System
        };
        let applied = instance.sim.apply((entity, entity, None), path, via, now);
        instance.sim.effects.spawns.extend(applied.spawns);
        events.extend(applied.events);
    }
    events
}

/// The effects of `paths` on `entity` ended, told.
fn take_off(instance: &mut Instance, entity: EntityId, paths: &[(String, u64)]) -> Vec<Outgoing> {
    let held = instance.sim.effects.on(entity);
    let gone = held.filter(|effect| paths.iter().any(|(path, _)| *path == effect.prefab));
    let ids = gone.map(|effect| effect.id).collect();
    instance.sim.end_effects(ids, true)
}

/// A follower's coming, told: its spawns, then its first updates.
#[derive(Default)]
struct Brought {
    id: Option<EntityId>,
    spawns: Vec<Outgoing>,
    firsts: Vec<Outgoing>,
    children: Vec<(String, u64)>,
}

/// `session`'s follower of `item` comes at `now`: at `at` in the form of its place, else beside
/// its player in the entry's; shown to its player and to those in range ([`Instance::admit_follower`]),
/// its spawners set a period on. Its children are its caller's to put on.
fn bring(
    instance: &mut Instance,
    session: SessionId,
    item: &Item,
    at: Option<[f32; 3]>,
    now: Instant,
) -> Brought {
    let content = Arc::clone(instance.content());
    let data = data();
    let Some(npc) = content.companions.npcs.get(&item.prefab) else {
        return Brought::default();
    };
    let Some(owner) = instance.sim.players.get(&session).map(|p| p.entity) else {
        return Brought::default();
    };
    let Some((id, place)) = instance.sim.cave_follower(session, npc, at, now) else {
        return Brought::default();
    };
    let children = gives(&content, item).1;
    let spawners = (children.iter())
        .filter(|child| child.period > 0.0)
        .map(|child| {
            let period = Duration::from_secs_f64(child.period);
            let own = child.component == STAT_EFFECT_COMPONENT;
            Spawner {
                child: child.path.clone(),
                component: child.component,
                period,
                next: now + period,
                own: own.then(|| instance.sim.ids.next()),
            }
        })
        .collect();
    let mut due = vec![(now + Duration::from_millis(data.next.after_ms), Due::State)];
    if at.is_none() {
        due.push((now + Duration::from_millis(data.place_ms), Due::Place));
    }
    let follower = Follower {
        owner: session,
        item: item.id,
        spawners,
        due,
        named: false,
    };
    instance.sim.ents.companion_follower.insert(id, follower);
    let others = data.audience == Audience::InRange;
    let viewers = instance.admit_follower(id, session, others, now);
    let mut brought = Brought {
        id: Some(id),
        children: held_children(children.into_iter().map(|c| (c.path, c.component))),
        ..Brought::default()
    };
    for to in viewers {
        let entry = to == session && at.is_none();
        let form = if entry { Form::Entry } else { Form::At(place) };
        let spawned = CompanionEvent::Spawned {
            follower: id,
            owner,
            npc: npc.clone(),
            form,
        };
        let ground = if entry {
            data.first.entry_ground
        } else {
            data.first.swap_ground
        };
        let first = CompanionEvent::First {
            follower: id,
            ground,
            state: data.first.state,
        };
        brought
            .spawns
            .push(Outgoing::new(to, WorldEvent::Companion(spawned)));
        brought
            .firsts
            .push(Outgoing::new(to, WorldEvent::Companion(first)));
    }
    brought
}

/// The follower `id` goes at `now`, told to those shown it but `except`.
fn take_away(
    instance: &mut Instance,
    id: EntityId,
    except: Option<SessionId>,
    now: Instant,
) -> Vec<Outgoing> {
    let Some(position) = instance.sim.at(id, now) else {
        return Vec::new();
    };
    let seers = instance.sim.seers(id).filter(|&to| Some(to) != except);
    let seers: Vec<SessionId> = seers.collect();
    instance.sim.ents.despawn(id);
    instance.sim.sights.removed(id);
    super::hooks::forget(instance, id);
    let gone = WorldEvent::AllyGone { ally: id, position };
    (seers.into_iter())
        .map(|to| Outgoing::new(to, gone.clone()))
        .collect()
}

/// `session`'s player joined at `now` (the join hook, after the loadout's bind): its companion's
/// rows on, G.A.S. full at a new maximum, its follower beside it and its children on, told; its
/// entry names the follower ([`entry_named`]).
pub fn joined(instance: &mut Instance, session: SessionId, now: Instant) -> Vec<Outgoing> {
    let content = Arc::clone(instance.content());
    let Some(player) = instance.sim.players.get_mut(&session) else {
        return Vec::new();
    };
    if player.explorer.is_none() {
        return Vec::new();
    }
    let change = restat(player, &content);
    let (entity, max) = (player.entity, player.stats.max_health());
    let item = held(&player.inventory).cloned();
    if !change.is_empty()
        && let Some(vitals) = instance.sim.ents.vitals.get_mut(&entity)
    {
        vitals.set_gas(max, max);
    }
    let Some(item) = item else {
        return Vec::new();
    };
    let brought = bring(instance, session, &item, None, now);
    let mut events = brought.spawns;
    events.extend(brought.firsts);
    let named = brought
        .id
        .and_then(|id| instance.sim.ents.companion_follower.get_mut(&id));
    if let Some(follower) = named {
        follower.named = true;
        events.extend(put_on(instance, entity, &brought.children, now));
    }
    events
}

/// `events` of `session`'s join split: its follower's entry spawn and first update, which its game
/// connection sends in their own frame before the entry frame (module docs), and the rest, each in
/// order.
#[must_use]
pub fn split_entry_spawn(
    events: Vec<Outgoing>,
    session: SessionId,
) -> (Vec<Outgoing>, Vec<Outgoing>) {
    let followers: Vec<EntityId> = (events.iter())
        .filter(|out| out.to == session)
        .filter_map(|out| match &out.event {
            WorldEvent::Companion(CompanionEvent::Spawned {
                follower,
                form: Form::Entry,
                ..
            }) => Some(*follower),
            _ => None,
        })
        .collect();
    events.into_iter().partition(|out| {
        let follower = match &out.event {
            WorldEvent::Companion(
                CompanionEvent::Spawned { follower, .. } | CompanionEvent::First { follower, .. },
            ) => Some(follower),
            _ => None,
        };
        out.to == session && follower.is_some_and(|id| followers.contains(id))
    })
}

/// The 0x3AA slot of `session`'s companion and its follower, which its entry's item names in
/// 0x378 f1 (module docs); `None` without one.
#[must_use]
pub fn entry_named(instance: &Instance, session: SessionId) -> Option<(usize, EntityId)> {
    let player = instance.sim.players.get(&session)?;
    let item = held(&player.inventory)?.id;
    let followers = instance.sim.ents.companion_follower.iter();
    let mut mine = followers.filter(|(_, f)| f.owner == session && f.item == item && f.named);
    let (&id, _) = mine.next()?;
    Some((slot()?, id))
}

/// `session`'s player leaves at `now`: its follower goes, told to the others shown it.
pub fn left(instance: &mut Instance, session: SessionId, now: Instant) -> Vec<Outgoing> {
    let mut events = Vec::new();
    for id in followers_of(instance, session) {
        events.extend(take_away(instance, id, Some(session), now));
    }
    events
}

/// `session`'s companion after a rebind at `now` (module docs): before the answer, a swap's spawn,
/// removal and first update and its children's changes; after it, the new item's 0x378 f1.
pub(crate) fn rebound(
    instance: &mut Instance,
    session: SessionId,
    now: Instant,
) -> (Vec<Outgoing>, Vec<Outgoing>) {
    let Some(player) = instance.sim.players.get(&session) else {
        return (Vec::new(), Vec::new());
    };
    let entity = player.entity;
    let item = held(&player.inventory).cloned();
    let size = (player.inventory.container(ContainerKind::Modules)).map_or(0, |c| c.len());
    let old = followers_of(instance, session).into_iter().next();
    let follower = old.and_then(|id| instance.sim.ents.companion_follower.get(&id));
    let kept = follower
        .zip(item.as_ref())
        .is_some_and(|(f, i)| f.item == i.id);
    let mut before = Vec::new();
    let new = if kept {
        old
    } else {
        let was: Vec<(String, u64)> = follower.map_or_else(Vec::new, |f| {
            let spawners = f.spawners.iter();
            held_children(spawners.map(|s| (s.child.clone(), s.component)))
        });
        let at = old.and_then(|id| instance.sim.at(id, now));
        let brought = match &item {
            Some(item) => {
                let beside = |instance: &Instance| {
                    let player = instance.sim.players.get(&session)?;
                    let by = instance.content().data.tuning().allies.beside;
                    let [x, y, z] = player.position.to_array();
                    Some([x + by[0], y, z + by[1]])
                };
                let at = at.or_else(|| beside(instance));
                bring(instance, session, item, at, now)
            }
            None => Brought::default(),
        };
        before.extend(brought.spawns);
        if let Some(old) = old {
            before.extend(take_away(instance, old, None, now));
        }
        before.extend(brought.firsts);
        let gone: Vec<(String, u64)> = (was.iter())
            .filter(|child| !brought.children.contains(child))
            .cloned()
            .collect();
        let came: Vec<(String, u64)> = (brought.children.iter())
            .filter(|child| !was.contains(child))
            .cloned()
            .collect();
        before.extend(take_off(instance, entity, &gone));
        before.extend(put_on(instance, entity, &came, now));
        brought.id
    };
    let mut after = Vec::new();
    let named = new.and_then(|id| instance.sim.ents.companion_follower.get_mut(&id));
    if let (Some(follower), Some(new), Some(slot)) = (named, new, slot())
        && !follower.named
    {
        follower.named = true;
        let named = CompanionEvent::Named {
            player: entity,
            slot,
            size,
            npc: new,
        };
        after.push(Outgoing::new(session, WorldEvent::Companion(named)));
    }
    (before, after)
}

/// The followers' clock at `now`: their updates due, then their spawners' fires (module docs).
pub fn tick(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    let ids: Vec<EntityId> = instance
        .sim
        .ents
        .companion_follower
        .keys()
        .copied()
        .collect();
    let mut events = Vec::new();
    for id in ids {
        let Some(follower) = instance.sim.ents.companion_follower.get_mut(&id) else {
            continue;
        };
        let (owner, dressed) = (follower.owner, follower.named);
        let (due, later): (Vec<_>, Vec<_>) = follower.due.drain(..).partition(|(at, _)| *at <= now);
        follower.due = later;
        let mut fired = Vec::new();
        for spawner in &mut follower.spawners {
            if spawner.next > now {
                continue;
            }
            if dressed {
                fired.push((spawner.child.clone(), spawner.component, spawner.own));
            }
            spawner.next += spawner.period;
            if spawner.next <= now {
                spawner.next = now + spawner.period;
            }
        }
        for (_, what) in due {
            let event = match what {
                Due::State => Some(CompanionEvent::State {
                    follower: id,
                    state: data().next.state,
                }),
                Due::Place => {
                    (instance.sim.at(id, now)).map(|at| CompanionEvent::Placed { follower: id, at })
                }
            };
            let Some(event) = event else {
                continue;
            };
            let seers: Vec<SessionId> = instance.sim.seers(id).collect();
            let to = |to| Outgoing::new(to, WorldEvent::Companion(event.clone()));
            events.extend(seers.into_iter().map(to));
        }
        events.extend(fire(instance, owner, &fired, now));
    }
    events
}

/// The fires of `fired` for `owner`'s player at `now`: a 0x110 child's `ResetActivationTime` of
/// its own id, to its player; any other child put on again, which refreshes it.
fn fire(
    instance: &mut Instance,
    owner: SessionId,
    fired: &[(String, u64, Option<EntityId>)],
    now: Instant,
) -> Vec<Outgoing> {
    let Some(entity) = instance.sim.players.get(&owner).map(|p| p.entity) else {
        return Vec::new();
    };
    let mut events = Vec::new();
    for (child, component, own) in fired {
        match own {
            Some(own) => {
                let reset = WorldEvent::EffectRefreshed {
                    holder: entity,
                    effect: *own,
                    map: EffectMap::F1,
                    component: *component,
                    index: component / 2,
                    source: None,
                    start: now,
                    grown: Vec::new(),
                    patch: false,
                };
                events.push(Outgoing::new(owner, reset));
            }
            None => events.extend(put_on(
                instance,
                entity,
                &[(child.clone(), *component)],
                now,
            )),
        }
    }
    events
}

/// The follower `id` shown at `now` to `session`, whose column view came to hold it: its spawn in
/// the form of its place, its first update and next state, and its leg when it walks.
pub(crate) fn shown(
    instance: &mut Instance,
    id: EntityId,
    session: SessionId,
    now: Instant,
) -> Vec<Outgoing> {
    let data = data();
    let sim = &instance.sim;
    let (Some(follower), Some(follow), Some(at)) = (
        sim.ents.companion_follower.get(&id),
        sim.ents.ally.get(&id),
        sim.at(id, now),
    ) else {
        return Vec::new();
    };
    let Some(owner) = sim.players.get(&follower.owner).map(|p| p.entity) else {
        return Vec::new();
    };
    let mut told = vec![
        WorldEvent::Companion(CompanionEvent::Spawned {
            follower: id,
            owner,
            npc: follow.npc.clone(),
            form: Form::At(at),
        }),
        WorldEvent::Companion(CompanionEvent::First {
            follower: id,
            ground: data.first.swap_ground,
            state: data.first.state,
        }),
        WorldEvent::Companion(CompanionEvent::State {
            follower: id,
            state: data.next.state,
        }),
    ];
    if follow.moving() {
        let yaw = sim.ents.place.get(&id).and_then(|place| place.yaw);
        told.push(WorldEvent::AllyMoved {
            ally: id,
            position: at,
            velocity: follow.velocity,
            yaw: yaw.unwrap_or_default(),
            pace: follow.pace,
            was: crate::allies::SPAWN_PACE,
        });
    }
    told.into_iter()
        .map(|event| Outgoing::new(session, event))
        .collect()
}

/// `entity` first sent to `session`: nothing; a follower is the column view's (`shown`).
pub fn first_sent(instance: &mut Instance, entity: EntityId, session: SessionId) -> Vec<Outgoing> {
    let _ = (instance, entity, session);
    Vec::new()
}

/// The parts of a device's send: none (a follower is not a device).
#[must_use]
pub fn view_parts(instance: &Instance, entity: EntityId, awake: bool, woke: bool) -> Vec<Part> {
    let _ = (instance, entity, awake, woke);
    Vec::new()
}

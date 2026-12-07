//! A player's craft on the wire: its own crafting component 0x7A and the crafting notice (the
//! `crate::world::host` encode table's `CraftStarted` and `Crafted` rows), the answers to a recipe
//! item learnt, and a station's
//! categories (f14, sent to all; [`station_spawn`]).
//!
//! The server writes these fields of 0x7A, each owner-only (FACT, components.md): f3 the recipe,
//! f6 whether a craft runs, f7 the items after the one being made, f8 the items made, f13 the
//! skill in each profession, f17 the featured craft the client bought and f18 the histories of
//! the limited crafts, entry k − 1 for reset kind k, each `{0 recipes, 1 counts, 2 {0 next
//! reset}, 3 steps}` (OBSERVED, every own 0x7A of the five goldens; FACT `FUN_1403228d0`,
//! `FUN_140758020`, `FUN_1407576e0`, `FUN_140758d60`). An entry goes whole, which replaces the
//! client's vectors (INFERRED; the official form of a change is UNKNOWN). f11 is the all-time
//! history, the same `{0 recipes, 1 counts, 2 {0 timepoint}, 3 steps}` (OBSERVED, every own 0x7A of
//! the goldens; no reader of it in the client, FACT): whole at the entry, its timepoint 0 (ours: one
//! that never resets), and at each item made as the official deltas were, a recipe first crafted
//! added at the end and only the changed count and steps set (OBSERVED, map-goldens: `{0: [n] = key,
//! 1: [n] = 1, 3: [n] = 1}`, then `{1: [i], 3: [i]}`); trvd counts both as items. f5 and f15 are
//! left out: the client runs its progress bar on its own clock from its request (FACT
//! `FUN_1403228d0`). On the wire the component has a
//! second, empty section, which the client never reads (FACT: a body is cut by its length before
//! the visitor runs, protocol-map entities.md): the entry's body carries it, as the official one
//! did; a delta does not.

use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Message, RawMessage};
use std::collections::BTreeMap;

use libretrv_content::tables::Category;
use libretrv_entity::{Body, BuildError, Delta, Obj, UpdateBuilder, Val};
use libretrv_world::inventory::InventoryUpdate;
use libretrv_world::{AllTime, Crafted, Crafting, History};

use super::inventory::inventory_update_then;
use super::store::item_rpc_reply;
use crate::world::net_event::{self, Param};

/// The crafting component.
pub const CRAFTING_COMPONENT: u64 = libretrv_content::tables::CRAFTING_COMPONENT;

/// The notice of a completed craft (OBSERVED, 8 of 8 crafts).
const CRAFTING_COMPLETE: &str = "$Crafting_Complete";

/// What a 0x7A delta sets of the own player's crafting (module docs); `None` leaves a field as
/// the client holds it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CraftingChange {
    /// f3: the recipe crafted, as the collection spells its id.
    pub recipe: Option<String>,
    /// f6: whether a craft runs.
    pub crafting: Option<bool>,
    /// f7: the items after the one being made; −1 once the craft ends.
    pub left: Option<i64>,
    /// f8: the items made.
    pub done: Option<i64>,
    /// f13: the skill in each profession, whole.
    pub skills: Option<Vec<u32>>,
    /// f17: the featured craft bought.
    pub featured: Option<String>,
    /// f18: these histories whole, by reset kind.
    pub histories: BTreeMap<i64, History>,
    /// f11: a recipe's entry of the all-time history (module docs).
    pub all_time: Option<AllTime>,
}

/// The delta of `change`.
fn crafting_delta(change: &CraftingChange) -> Result<Delta, BuildError> {
    let mut delta = Delta::new(CRAFTING_COMPONENT)?;
    if let Some(recipe) = &change.recipe {
        delta.set(3, Val::Str(recipe.clone()))?;
    }
    if let Some(crafting) = change.crafting {
        delta.set(6, Val::Bool(crafting))?;
    }
    if let Some(left) = change.left {
        delta.set(7, Val::Int(left))?;
    }
    if let Some(done) = change.done {
        delta.set(8, Val::Int(done))?;
    }
    if let Some(entry) = &change.all_time {
        delta.set(11, all_time_entry(entry))?;
    }
    if let Some(skills) = &change.skills {
        delta.set(13, skill_list(skills))?;
    }
    if let Some(featured) = &change.featured {
        delta.set(17, Val::Str(featured.clone()))?;
    }
    if !change.histories.is_empty() {
        delta.set(18, histories(change.histories.iter().map(|(&k, h)| (k, h))))?;
    }
    Ok(delta)
}

/// f18 with the histories of `kinds`: entry k − 1 of kind k (module docs; trvd counts a
/// recipe's steps as its items).
fn histories<'a>(kinds: impl Iterator<Item = (i64, &'a History)>) -> Val {
    let mut entries = Obj::new();
    for (kind, history) in kinds {
        let Ok(at) = u64::try_from(kind - 1) else {
            continue;
        };
        let (keys, counts): (Vec<Val>, Vec<Val>) = history
            .crafts
            .iter()
            .map(|(id, &count)| (Val::Str(id.clone()), Val::Int(i64::from(count))))
            .unzip();
        let next = Obj::new().with(0, Val::I64(history.next));
        let entry = Obj::new()
            .with(0, Val::List(keys))
            .with(1, Val::List(counts.clone()))
            .with(2, Val::Obj(next))
            .with(3, Val::List(counts));
        entries = entries.with(at, Val::Obj(entry));
    }
    Val::Obj(entries)
}

/// f11 whole: the all-time history `crafted`, its timepoint 0 (module docs).
fn all_time(crafted: &[Crafted]) -> Val {
    let (keys, counts): (Vec<Val>, Vec<Val>) = crafted
        .iter()
        .map(|entry| (Val::Str(entry.recipe.clone()), count(entry.count)))
        .unzip();
    let next = Obj::new().with(0, Val::I64(0));
    let history = Obj::new()
        .with(0, Val::List(keys))
        .with(1, Val::List(counts.clone()))
        .with(2, Val::Obj(next))
        .with(3, Val::List(counts));
    Val::Obj(history)
}

/// f11 in a delta: `entry`'s count and steps, and its recipe when it was added (module docs).
fn all_time_entry(entry: &AllTime) -> Val {
    let len = entry.len as u64;
    let at = entry.at as u64;
    let one = |value| Val::Elements {
        count: len,
        items: vec![(at, value)],
    };
    let mut history = Obj::new();
    if let Some(recipe) = &entry.added {
        history = history.with(0, one(Val::Str(recipe.clone())));
    }
    let history = history
        .with(1, one(count(entry.count)))
        .with(3, one(count(entry.count)));
    Val::Obj(history)
}

/// A count as the histories' int vectors hold it.
fn count(count: u32) -> Val {
    Val::Int(i64::from(count))
}

fn skill_list(skills: &[u32]) -> Val {
    Val::List(
        skills
            .iter()
            .map(|skill| Val::Int(i64::from(*skill)))
            .collect(),
    )
}

/// The own entity's 0x7A at the entry of a player of `crafting`: f11, the all-time history, f13,
/// the skill in each profession, and f18, all eight histories, those it lacks empty with
/// timepoint 0; then the empty second section (module docs). The official one carried the last
/// craft's f3, f5, f7, f8 and f15 too; the client reads them only while f6 is set (FACT
/// `FUN_1407578b0`), so trvd leaves them out.
///
/// # Errors
///
/// [`BuildError`] when the body does not fit the client's class, a bug here.
pub fn crafting_body(crafting: &Crafting) -> Result<Vec<u8>, BuildError> {
    let mut body = Body::new(CRAFTING_COMPONENT)?;
    body.set(11, all_time(crafting.crafted()))?;
    body.set(13, skill_list(&crafting.skills()))?;
    let none = History::default();
    let kinds = (1..=8).map(|kind| (kind, crafting.history(kind).unwrap_or(&none)));
    body.set(18, histories(kinds))?;
    let mut bytes = body.encode();
    bytes.push(0x1E);
    Ok(bytes)
}

/// `WORLD_ENTITY_UPDATE` of the player `entity` with a delta of each container `update` changed,
/// in container order, then 0x7A's delta of `change` (OBSERVED: each item made came in one update
/// with its containers' deltas and 0x7A; the official order put the output's container first,
/// INFERRED harmless, as the client applies each component's delta on its own).
///
/// # Errors
///
/// [`BuildError`] when a delta does not fit the client's class, a bug here.
pub fn crafting_update(
    entity: u64,
    update: &InventoryUpdate,
    change: &CraftingChange,
    items: &libretrv_content::tables::ItemCatalog,
) -> Result<RawMessage, BuildError> {
    inventory_update_then(entity, update, &crafting_delta(change)?, items)
}

/// A placed crafting station's spawn ([`super::placed_object_spawn`]) with 0x7A f14, the
/// `categories` it lists, over its prefab's: the station window lists a station's live f14 (FACT,
/// `FUN_14031c120`).
///
/// # Errors
///
/// [`BuildError`] when the body does not fit the client's class, a bug here.
pub fn station_spawn(
    entity: u64,
    path: &str,
    cell: [i32; 3],
    rotation: u8,
    categories: &[Category],
) -> Result<RawMessage, BuildError> {
    let category = |category: &Category| {
        let recipes = category.recipes.iter().cloned().map(Val::Str).collect();
        let name = Val::Str(category.name.clone());
        let category = Obj::new().with(0, name).with(1, Val::List(recipes));
        Val::Obj(category.with(2, Val::Bool(false)))
    };
    let mut crafting = Body::new(CRAFTING_COMPONENT)?;
    crafting.set(14, Val::List(categories.iter().map(category).collect()))?;
    let mut run = UpdateBuilder::new();
    run.push(&crafting);
    let more = run.bytes();
    Ok(super::placed_object_spawn_with(
        entity, path, cell, rotation, &more,
    ))
}

/// `WORLD_LOC_NOTIFICATION {1: "$Crafting_Complete", 3: -65536}`, once per completed craft, just
/// before its last update and in its frame (OBSERVED, 8 of 8).
#[must_use]
pub fn crafting_complete() -> RawMessage {
    wire::WorldLocNotification {
        key: CRAFTING_COMPLETE.to_owned(),
        unknown_3: Some(-65_536),
        ..wire::WorldLocNotification::default()
    }
    .to_raw()
}

/// `OnConsumed (i64 0, uint 0)` on the collectable component of `item`, a recipe item in
/// `container` whose recipes the player learnt ([`item_rpc_reply`], in the dragon souls' form,
/// OBSERVED); both values' meanings are UNKNOWN, the second 0 shows the client's collection prompt
/// (FACT, `FUN_140237640`).
#[must_use]
pub fn recipe_learnt(own: u64, container: u32, item: i64) -> RawMessage {
    item_rpc_reply(
        own,
        container,
        item,
        net_event::ON_CONSUMED,
        net_event::COLLECTABLE_COMPONENT_ID.into(),
        &[Param::Int64(0), Param::Uint(0)],
    )
}

/// `OnConsumed (i64 own)` on the dragon soul component of `item`, a soul in `container` used up
/// by the own entity `own` ([`item_rpc_reply`]): the client plays the soul's sound and particle on
/// `own` and shows "Ascended {0} {1} Dragon Souls" (FACT, `FUN_14024a150`, `FUN_140249e00`;
/// OBSERVED 4 of 4, the hub golden, with the request's field 4).
#[must_use]
pub fn soul_consumed(own: u64, container: u32, item: i64) -> RawMessage {
    item_rpc_reply(
        own,
        container,
        item,
        net_event::ON_CONSUMED,
        net_event::DRAGON_SOUL_COMPONENT_ID.into(),
        &[Param::Int64(own.cast_signed())],
    )
}

/// `SetRandomCollectableName (key, int kind)` on the collectable component of `item`, a stash in
/// `container`: the collectable it drew, which the prompt of the [`recipe_learnt`] after it shows
/// (FACT the RPC and its types; the values a `Collectable`'s name and
/// type, and the order, INFERRED).
#[must_use]
pub fn random_collectable(own: u64, container: u32, item: i64, key: &str, kind: i64) -> RawMessage {
    item_rpc_reply(
        own,
        container,
        item,
        net_event::SET_RANDOM_COLLECTABLE_NAME,
        net_event::COLLECTABLE_COMPONENT_ID.into(),
        &[Param::text(key), Param::Int(kind)],
    )
}

/// `RECIPE_UNLOCK_FAIL {0: false, 1: recipe}`: a recipe item whose recipes the player knows (the
/// client reads field 0 alone and shows `$RecipeUnlockFail`, FACT `FUN_14031e910`; field 1 the
/// recipe, INFERRED).
#[must_use]
pub fn recipe_unlock_fail(recipe: &str) -> RawMessage {
    wire::RecipeUnlockFail {
        unknown_0: Some(false),
        unknown_1: Some(libretrv_codec::Secret::new(recipe.to_owned())),
        ..wire::RecipeUnlockFail::default()
    }
    .to_raw()
}

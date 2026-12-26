//! A player's craft on the wire: its own crafting component 0x7A and the crafting notice (the
//! `crate::world::host` encode table's `CraftStarted` and `Crafted` rows), the answers to a recipe
//! item learnt, and a station's
//! categories (f14, sent to all; [`station_spawn`]).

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

pub const CRAFTING_COMPONENT: u64 = libretrv_content::tables::CRAFTING_COMPONENT;

/// The notice of a completed craft.
const CRAFTING_COMPLETE: &str = "$Crafting_Complete";

/// What a 0x7A delta sets of the player's own crafting; `None` leaves a field as
/// the client holds it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CraftingChange {
    /// f3: the recipe crafted, as the collection spells its id.
    pub recipe: Option<String>,
    /// f6: whether a craft runs.
    pub crafting: Option<bool>,
    /// f7: the items after the one being made; -1 once the craft ends.
    pub left: Option<i64>,
    /// f8: the items made.
    pub done: Option<i64>,
    /// f13: the skill in each profession, whole.
    pub skills: Option<Vec<u32>>,
    /// f17: the featured craft bought.
    pub featured: Option<String>,
    /// f18: these histories whole, by reset kind.
    pub histories: BTreeMap<i64, History>,
    /// f11: a recipe's entry of the all-time history.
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

/// f18 with the histories of `kinds`: entry k - 1 of kind k (trvd counts a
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

/// f11 whole: the all-time history `crafted`, its timepoint 0.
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

/// f11 in a delta: `entry`'s count and steps, and its recipe when it was added.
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
/// timepoint 0; then the empty second section.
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
/// in container order, then 0x7A's delta of `change`. The official server sends each item made
/// in one update with its containers' deltas and 0x7A, the output's container first. The order
/// should be harmless, as the client applies each component's delta on its own.
pub fn crafting_update(
    entity: u64,
    update: &InventoryUpdate,
    change: &CraftingChange,
    items: &libretrv_content::tables::ItemCatalog,
) -> Result<RawMessage, BuildError> {
    inventory_update_then(entity, update, &crafting_delta(change)?, items)
}

/// A placed crafting station's spawn ([`super::placed_object_spawn`]) with 0x7A f14, the
/// `categories` it lists, over its prefab's: the station window lists a station's live f14
/// (`FUN_14031c120`).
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
/// before its last update and in its frame.
#[must_use]
pub fn crafting_complete() -> RawMessage {
    wire::WorldLocNotification {
        key: CRAFTING_COMPLETE.to_owned(),
        unknown_3: Some(-65_536),
        ..wire::WorldLocNotification::default()
    }
    .to_raw()
}

/// `OnConsumed (i64 own, uint 0)` on the collectable component of `item`, a recipe item or another
/// collectable in `container` that the player learnt ([`item_rpc_reply`], in the dragon souls'
/// form, Seen). The client plays its sound and particle on the entity of the first value, none
/// for 0, and shows its collection prompt unless the second is set (`FUN_140237470`).
#[must_use]
pub fn recipe_learnt(own: u64, container: u32, item: i64) -> RawMessage {
    item_rpc_reply(
        own,
        container,
        item,
        net_event::ON_CONSUMED,
        net_event::COLLECTABLE_COMPONENT_ID.into(),
        &[Param::Int64(own.cast_signed()), Param::Uint(0)],
    )
}

/// `OnConsumed (i64 own)` on the dragon soul component of `item`, a soul in `container` used up by
/// the player's own entity `own` ([`item_rpc_reply`]). The client plays the soul's sound and
/// particle on `own` and shows "Ascended {0} {1} Dragon Souls" (`FUN_14024a150`, `FUN_140249e00`).
/// It carries the request's field 4.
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
/// `container`. It names the collectable it drew, which the prompt of the [`recipe_learnt`] after
/// it shows. The values, a `Collectable`'s name and type, and the order are guesses.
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

/// `RECIPE_UNLOCK_FAIL {0: false, 1: recipe}`: a recipe item whose recipes the player knows. The
/// client reads field 0 alone and shows `$RecipeUnlockFail` (`FUN_14031e910`). Field 1 is
/// probably the recipe.
#[must_use]
pub fn recipe_unlock_fail(recipe: &str) -> RawMessage {
    wire::RecipeUnlockFail {
        unknown_0: Some(false),
        unknown_1: Some(libretrv_codec::Secret::new(recipe.to_owned())),
        ..wire::RecipeUnlockFail::default()
    }
    .to_raw()
}

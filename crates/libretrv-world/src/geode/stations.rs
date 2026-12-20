//! The hub's upgrade stations: a module's upgrade at the Module Forge and a geode
//! companion's at the Companion Trainer, along the item's tree; trvd's `world/host/upgrades.rs`
//! answers them and clears the upgrade slot.

use std::sync::Arc;

use libretrv_content::tables::{ItemDef, Material, UpgradeTree, item_type, upgrade_station};

use super::Refusal;
use crate::events::{Outgoing, SessionId};
use crate::geom::Position;
use crate::inventory::{ContainerKind, Inventory, InventoryUpdate, ItemData, Upgrades, local_slot};
use crate::moves::inventory_events;
use crate::registry::Registry;

/// data/geode/stations.yaml (each value's mark is the file's).
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StationsData {
    /// Where its values come from.
    pub src: String,
    /// An upgrade's answer.
    pub upgrade: UpgradeData,
}

/// stations.yaml `upgrade`.
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpgradeData {
    /// How long after the request the answer goes out.
    pub answer_ms: u64,
    /// How long after the player's `ResetUpgradeSlot` its slot is cleared.
    pub ack_clear_ms: u64,
    /// The `KMetaExperienceType` both tracks pay an upgrade under, its points the tracks' own.
    pub mastery_source: i64,
}

/// The containers an upgrade names its item in.
pub const CONTAINERS: [ContainerKind; 3] = [
    ContainerKind::Discovery,
    ContainerKind::Geode,
    ContainerKind::Modules,
];

/// One `UpgradeItem` of a module or a companion.
#[derive(Debug, Clone, PartialEq)]
pub struct UpgradeAsk<'a> {
    /// The slot, of the container's own numbering.
    pub slot: i64,
    /// The container's registry index.
    pub container: i64,
    /// The node asked for.
    pub node: &'a str,
    /// The station named, where it stands and its upgrade kind; `None` for none.
    pub station: Option<(Position, i64)>,
}

/// What an upgrade upgraded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Upgraded {
    /// A module, at the Module Forge.
    Module,
    /// A geode companion, at the Companion Trainer.
    Companion,
}

/// A done upgrade, for its answer.
#[derive(Debug, Clone, PartialEq)]
pub struct Done {
    /// What it upgraded.
    pub what: Upgraded,
    /// The item's prefab.
    pub prefab: String,
    /// The nodes it holds now.
    pub level: u32,
    /// The bags' changes, to the player and the others present.
    pub events: Vec<Outgoing>,
}

/// What an item of `def` is, and the station kind that upgrades it; `None` for neither.
fn upgraded(def: &ItemDef) -> Option<(Upgraded, i64)> {
    match def.item_type {
        item_type::MODULE => Some((Upgraded::Module, upgrade_station::MODULE_UPGRADER)),
        item_type::GEODE_COMPANION => Some((Upgraded::Companion, upgrade_station::COMPANION_FORGE)),
        _ => None,
    }
}

/// `UpgradeItem` of `session`'s player.
pub fn upgrade(
    registry: &mut Registry,
    session: SessionId,
    ask: &UpgradeAsk<'_>,
) -> Result<Option<Done>, Refusal> {
    let Some(player) = registry.player(session) else {
        return Ok(None);
    };
    let content = Arc::clone(registry.content());
    let at = u32::try_from(ask.container)
        .ok()
        .and_then(ContainerKind::from_index);
    let at = at
        .filter(|kind| CONTAINERS.contains(kind))
        .and_then(|kind| {
            let local = local_slot(kind, u32::try_from(ask.slot).ok()?)?;
            Some((kind, local))
        });
    let (kind, local) = at.ok_or(Refusal::NotModule)?;
    let held = (player.inventory.container(kind)).and_then(|container| container.get(local));
    let held = held.ok_or(Refusal::NotModule)?;
    let def = content
        .items
        .get(&held.item.prefab)
        .ok_or(Refusal::NotModule)?;
    let (what, station_kind) = upgraded(def).ok_or(Refusal::NotModule)?;
    let tree = def.upgrade_tree.as_deref();
    let tree = tree.and_then(|tree| content.upgrade_trees.get(tree));
    let tree: &UpgradeTree = tree.ok_or(Refusal::NotModule)?;
    let reached = ask.station.filter(|(stands, kind)| {
        *kind == station_kind && crate::crafting::reaches(player.position, *stands, &content)
    });
    if reached.is_none() {
        return Ok(None);
    }
    let held_nodes = held.item.data.upgrades();
    if !tree.is_next(held_nodes, ask.node) {
        return Err(Refusal::UpgradeNotNext);
    }
    let mut nodes = held_nodes.to_vec();
    nodes.push(ask.node.to_owned());
    let (prefab, data) = (
        held.item.prefab.clone(),
        ItemData::Upgraded(Upgrades { nodes }),
    );
    let level = u32::try_from(data.upgrades().len()).unwrap_or(u32::MAX);
    let mut tried = player.inventory.clone();
    let mut update = pay(&mut tried, &tree.nodes[ask.node].cost, &content)?;
    let replaced = tried.replace_data(kind, local, data);
    update.merge(replaced.map_err(|_| Refusal::NotModule)?);
    let (account, entity) = (player.account, player.entity);
    let Some(player) = registry.player_mut(session) else {
        return Ok(None);
    };
    player.inventory = tried;
    let quick = registry.quick_slots_of(session, &update);
    registry.note_inventory(account, &update, quick);
    let others = match registry.located(session) {
        Ok((_, instance)) => instance.sessions().filter(|&to| to != session).collect(),
        Err(_) => Vec::new(),
    };
    Ok(Some(Done {
        what,
        prefab,
        level,
        events: inventory_events(session, entity, update, others),
    }))
}

/// Takes `cost` from `inventory` as a craft's ingredients ([`Inventory::take_prefab`]), all of it
/// or nothing.
fn pay(
    inventory: &mut Inventory,
    cost: &[Material],
    content: &crate::WorldContent,
) -> Result<InventoryUpdate, Refusal> {
    let mut update = InventoryUpdate::default();
    for material in cost {
        let count = u64::try_from(material.count).unwrap_or(0);
        if count == 0 {
            continue;
        }
        let taken = inventory.take_prefab(&material.prefab, count, &content.items);
        update.merge(taken.map_err(|_| Refusal::UpgradeCost)?);
    }
    Ok(update)
}

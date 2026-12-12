//! Item upgrades at the forges.
//!
//! Every forge window sends one request, `UpgradeItem (slot, container, type, station, booster,
//! arg)`, and applies nothing itself (FACT). [`Registry::upgrade_item`] redoes the client's check
//! in its order (FACT, `FUN_1406ebbf0`), then takes the cost and puts the new values in the item's
//! slot in one transaction ([`Inventory::replace_data`]); a refusal changes and sends nothing
//! (ours: no refusal answer is OBSERVED). A piece with no stats has them rolled at its first
//! upgrade (OBSERVED, 775 of 775 official pieces carried rolled values); a gem's upgrade is
//! answered first with `OnUpgradeFinished` (OBSERVED S1). The gear window's preview
//! ([`Registry::preview_upgrade`]) is the item as the upgrade would make it, carried in the
//! player's own 0x126 (FACT, `FUN_140336a90`; the answer's form INFERRED).

mod auras;
mod data;
mod gear;
mod gems;

pub use auras::{Aura, AuraBook, AuraEntry, AuraLists};
pub use data::{DeconstructLog, ForgeData, GemChance, GemLevels, GemReroll, StarGains};

use std::sync::Arc;

use libretrv_content::tables::{
    ItemDef, Material, Offer, Station, gem_upgrade_result, item_rarity, slot_type, upgrade_type,
};

use crate::WorldContent;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::gear::Dice;
use crate::geom::Position;
use crate::inventory::{
    ContainerKind, Inventory, InventoryUpdate, Item, ItemData, global_slot, local_slot,
    resolve_global,
};
use crate::registry::Registry;

/// The PlayerInventory's registry index: a request naming it names a global slot (FACT, the gear
/// window's `UpgradeItem`, `FUN_140335590`).
pub const PLAYER_INVENTORY: i64 = 8;

/// The upgrade types that need no station (FACT, `FUN_1407f00f0`).
const WITHOUT_STATION: [i64; 4] = [
    upgrade_type::ADD_GEM_QUALITY,
    upgrade_type::REPAIR_GEM,
    upgrade_type::UPGRADE_TREE_BONUS,
    upgrade_type::UPGRADE_GEM_TIER,
];

/// The slot types an upgrade takes, besides gems (FACT, `FUN_1406ebb10`).
const UPGRADED: [i64; 4] = [
    slot_type::WEAPON,
    slot_type::HAT,
    slot_type::FACE,
    slot_type::RING,
];

/// The types a ring is refused (FACT, `FUN_1406ebbf0`).
const NOT_FOR_RINGS: [i64; 4] = [
    upgrade_type::ADD_STAT,
    upgrade_type::REDUCE_MINIMUM_LEVEL,
    upgrade_type::PICK_NEW_STATS,
    upgrade_type::ADD_STAT_BONUS,
];

/// The types the gear window previews (FACT, `FUN_140337e20`).
const PREVIEWED: [i64; 2] = [
    upgrade_type::INCREASE_RARITY,
    upgrade_type::PICK_NEW_PARTICLES,
];

/// An `UpgradeItem` as the client sends it, with what the host knows of it.
#[derive(Clone, Copy)]
pub struct UpgradeRequest<'a> {
    /// The item's slot: a global slot with [`PLAYER_INVENTORY`], else a local one.
    pub slot: i64,
    /// [`PLAYER_INVENTORY`], or the registry index of the item's container.
    pub container: i64,
    /// What it does, an [`upgrade_type`].
    pub upgrade: i64,
    /// The station the request names, where it stands and what it is; `None` for none, or one
    /// whose window trvd does not serve.
    pub station: Option<(Position, &'a Station)>,
    /// The booster's prefab the window names, or empty.
    pub booster: &'a str,
    /// The gem roll the window names, or −1.
    pub arg: i64,
    /// The seed of what the upgrade rolls.
    pub seed: u64,
    /// Whether the player owns the aura of a collectable (`collections/aura/...`), which Change
    /// Aura puts on only then ([`AuraBook::next`]).
    pub owns_aura: &'a dyn Fn(&str) -> bool,
    /// The field 0 of the Chaos Forge's event (`itemupgradepicknewstats`) its client was shown
    /// live, which moves the Chaos Forge's kept rows (`gear::rerolled_from`); `None` without it.
    pub chaos_event: Option<i64>,
}

/// Why an upgrade changed nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ForgeRefusal {
    /// The player is in no world.
    #[error("the player is in no world")]
    NotInWorld,
    /// No station within reach that offers the type.
    #[error("no station within reach that offers it")]
    Station,
    /// No item in the slot.
    #[error("no item there")]
    NoItem,
    /// An item no upgrade takes, or a type its slot type is refused.
    #[error("an item that upgrade does not take")]
    NotUpgradable,
    /// A piece with no stats of its own whose stats cannot be rolled.
    #[error("a piece whose stats cannot be rolled")]
    Unrolled,
    /// The item's own rule refuses the type, or trvd forges no such type.
    #[error("the item does not allow it")]
    NotAllowed,
    /// A booster the type does not take.
    #[error("a booster that upgrade does not take")]
    Booster,
    /// A cost that is empty, or more than the player holds.
    #[error("the player lacks its cost")]
    Cost,
}

impl Registry {
    /// `UpgradeItem` of `session`'s player (module docs): checked as the client checks it, its
    /// cost taken and the item changed in place; every player present is told, as of a change of
    /// its gems, and a preview the player's window shows of the item comes again.
    ///
    /// # Errors
    ///
    /// The [`ForgeRefusal`] of the first check that fails.
    pub fn upgrade_item(
        &mut self,
        session: SessionId,
        request: &UpgradeRequest<'_>,
    ) -> Result<Vec<Outgoing>, ForgeRefusal> {
        let player = self.player(session).ok_or(ForgeRefusal::NotInWorld)?;
        let content = Arc::clone(self.content());
        let offer = offer(player.position, request, &content)?;
        let (kind, at) = resolve(request.slot, request.container).ok_or(ForgeRefusal::NoItem)?;
        let (held, def, mut data) = checked(&player.inventory, (kind, at), request, &content)?;
        let efficiency = player.stats.value(crate::stats::GEM_EFFICIENCY);
        let cost = cost(request, (def, &data), offer, efficiency, &content);
        if cost.is_empty() {
            return Err(ForgeRefusal::Cost);
        }
        let mut tried = player.inventory.clone();
        let mut update = take(&mut tried, &cost, &content)?;
        let gem = matches!(data, ItemData::Gem(_));
        let full = |data: &ItemData| match data {
            ItemData::Gem(gem) => crate::gems::counts_full(gem, def, &content),
            _ => (0, false),
        };
        let before = full(&data);
        let result = apply(&mut data, def, request, &content);
        let after = full(&data);
        let replaced = tried.replace_data(kind, at, data);
        update.merge(replaced.map_err(|_| ForgeRefusal::NoItem)?);
        let (account, entity, item) = (player.account, player.entity, held.id);
        let shown = player.previewed.filter(|(previewed, _)| *previewed == item);
        let player = self.player_mut(session).ok_or(ForgeRefusal::NotInWorld)?;
        player.inventory = tried;
        let quick = self.quick_slots_of(session, &update);
        self.note_inventory(account, &update, quick);
        let mut events = Vec::new();
        if gem {
            let container = kind.index();
            let finished = WorldEvent::UpgradeFinished {
                player: entity,
                container,
                item,
                result,
            };
            events.push(Outgoing::new(session, finished));
        }
        events.extend(self.forge_outcome(session, update, (kind, at)));
        if let Some((_, upgrade)) = shown {
            let mut again = *request;
            again.upgrade = upgrade;
            events.extend(self.preview_upgrade(session, &again).unwrap_or_default());
        }
        let (stats, whole) = (after.0.saturating_sub(before.0), after.1 && !before.1);
        if stats > 0 || whole {
            self.note_act(session, crate::Act::GemStatsFull { stats, whole });
        }
        Ok(events)
    }

    /// The prefabs of the materials [`Registry::upgrade_item`] of `request` would take of
    /// `session`'s player now (what an `upgradematerial` objective names); none where it would
    /// refuse.
    #[must_use]
    pub fn upgrade_materials(
        &self,
        session: SessionId,
        request: &UpgradeRequest<'_>,
    ) -> Vec<String> {
        let Some(player) = self.player(session) else {
            return Vec::new();
        };
        let content = self.content();
        let Ok(offer) = offer(player.position, request, content) else {
            return Vec::new();
        };
        let Some(at) = resolve(request.slot, request.container) else {
            return Vec::new();
        };
        let Ok((_, def, data)) = checked(&player.inventory, at, request, content) else {
            return Vec::new();
        };
        let efficiency = player.stats.value(crate::stats::GEM_EFFICIENCY);
        let cost = cost(request, (def, &data), offer, efficiency, content);
        cost.into_iter().map(|material| material.prefab).collect()
    }

    /// `PreviewUpgradeItem` of `session`'s player for the types that roll nothing (FACT,
    /// `FUN_140337e20`): the item as [`Registry::upgrade_item`] would make it, held by the window
    /// until [`Registry::clear_stored_item`].
    ///
    /// # Errors
    ///
    /// [`ForgeRefusal::NotAllowed`] for a type the window does not preview, or
    /// [`ForgeRefusal::NotInWorld`].
    pub fn preview_upgrade(
        &mut self,
        session: SessionId,
        request: &UpgradeRequest<'_>,
    ) -> Result<Vec<Outgoing>, ForgeRefusal> {
        if !PREVIEWED.contains(&request.upgrade) {
            return Err(ForgeRefusal::NotAllowed);
        }
        let preview = self.preview(session, request);
        let player = self.player_mut(session).ok_or(ForgeRefusal::NotInWorld)?;
        player.previewed = preview.as_ref().map(|(_, item)| (*item, request.upgrade));
        let player = player.entity;
        let event = WorldEvent::UpgradePreviewed { player, preview };
        Ok(vec![Outgoing::new(session, event)])
    }

    /// `ClearStoredItem` of `session`'s player: its window clears its preview itself (FACT), so
    /// the preview is forgotten and nothing is sent.
    pub fn clear_stored_item(&mut self, session: SessionId) {
        if let Some(player) = self.player_mut(session) {
            player.previewed = None;
        }
    }

    /// What `request` would make of `session`'s player's item, under a fresh id, and the item's id
    /// ([`Registry::preview_upgrade`]).
    fn preview(
        &self,
        session: SessionId,
        request: &UpgradeRequest<'_>,
    ) -> Option<(Item, EntityId)> {
        let player = self.player(session)?;
        let content = self.content();
        let slot = resolve(request.slot, request.container)?;
        let (held, def, mut data) = checked(&player.inventory, slot, request, content).ok()?;
        apply(&mut data, def, request, content);
        let made = Item {
            id: self.next_entity_id(),
            prefab: held.prefab.clone(),
            data,
            locked: held.locked,
            decay: held.decay.clone(),
        };
        Some((made, held.id))
    }

    /// What an upgrade of `session`'s player's item in slot `at` of `kind`, `update`, tells the
    /// players present: as a change of its gems does, the stats and power rank of a worn piece
    /// rebuilt in place, and its look with them (an aura's particles); but a worn piece the active
    /// class may no longer wear is unbound, as the authority checks it again (FACT, `FUN_14078a8c0`
    /// → `FUN_1407c0fe0`, which rebuilds the look too).
    fn forge_outcome(
        &mut self,
        session: SessionId,
        update: InventoryUpdate,
        (kind, at): (ContainerKind, usize),
    ) -> Vec<Outgoing> {
        let bound = global_slot(kind, at).and_then(|global| self.bound_at(session, global).ok());
        match bound {
            Some(slot_type) if self.unbind_unwearable(session, slot_type) => {
                self.gear_outcome(session, update, &[slot_type])
            }
            _ => self.gem_outcome(session, update, bound.is_some()),
        }
    }
}

/// The station's offer of the request's type (FACT, `FUN_1406eaf30`; check step 1): within reach,
/// as a craft's station ([`crate::crafting`]), with its flag set and its listed cost not empty,
/// the upgrade table's Common key 0 for the stars and the rarity step, gem tier 1's Reroll Stat
/// cost for that (FACT, `FUN_1407efc40`); `None` for a type that needs no station.
fn offer<'a>(
    at: Position,
    request: &UpgradeRequest<'a>,
    content: &WorldContent,
) -> Result<Option<&'a Offer>, ForgeRefusal> {
    if WITHOUT_STATION.contains(&request.upgrade) {
        return Ok(None);
    }
    let (stands, station) = request.station.ok_or(ForgeRefusal::Station)?;
    if !crate::crafting::reaches(at, stands, content) {
        return Err(ForgeRefusal::Station);
    }
    let offer = station
        .upgrades
        .as_ref()
        .and_then(|upgrades| upgrades.offer(request.upgrade))
        .ok_or(ForgeRefusal::Station)?;
    let listed = match request.upgrade {
        upgrade_type::ADD_QUALITY | upgrade_type::INCREASE_RARITY => {
            content.upgrades.cost(item_rarity::COMMON, 0)
        }
        upgrade_type::RESELECT_GEM_STATS => {
            let tier = content.gem_tiers.get(1);
            tier.map_or(&[][..], |tier| tier.reroll.as_slice())
        }
        _ => &offer.materials,
    };
    if listed.is_empty() {
        return Err(ForgeRefusal::Station);
    }
    Ok(Some(offer))
}

/// The container and local slot a request names: a global slot with [`PLAYER_INVENTORY`], else a
/// slot of the container of that registry index as the store numbers it ([`local_slot`]).
fn resolve(slot: i64, container: i64) -> Option<(ContainerKind, usize)> {
    if container == PLAYER_INVENTORY {
        return resolve_global(slot);
    }
    let kind = ContainerKind::from_index(u32::try_from(container).ok()?)?;
    Some((kind, local_slot(kind, u32::try_from(slot).ok()?)?))
}

/// The item in slot `at` of `kind` of `inventory`, its prefab's definition and the values
/// `request` works on, when they allow it (check steps 2 to 6).
fn checked<'a, 'c>(
    inventory: &'a Inventory,
    (kind, at): (ContainerKind, usize),
    request: &UpgradeRequest<'_>,
    content: &'c WorldContent,
) -> Result<(&'a Item, &'c ItemDef, ItemData), ForgeRefusal> {
    let held = inventory
        .container(kind)
        .and_then(|container| container.get(at))
        .ok_or(ForgeRefusal::NoItem)?;
    let def = content
        .items
        .get(&held.item.prefab)
        .ok_or(ForgeRefusal::NotUpgradable)?;
    let data = upgradable(def, &held.item, content)?;
    let slot_type = def
        .equip
        .as_ref()
        .map_or(slot_type::NONE, |equip| equip.slot_type);
    let gem = matches!(data, ItemData::Gem(_));
    if def.item_type == -1 || !(gem || UPGRADED.contains(&slot_type)) {
        return Err(ForgeRefusal::NotUpgradable);
    }
    if slot_type == slot_type::RING && NOT_FOR_RINGS.contains(&request.upgrade) {
        return Err(ForgeRefusal::NotUpgradable);
    }
    if !allows(&data, def, request, content) {
        return Err(ForgeRefusal::NotAllowed);
    }
    if !fits(request, &data, content) {
        return Err(ForgeRefusal::Booster);
    }
    Ok((&held.item, def, data))
}

/// Whether the request's booster is the one its type takes (check step 6; FACT, the gem window's
/// fixed options): a focus for Improve Stat, the Chaos Spark for Reroll Stat, the Chaos Flare for
/// Move Boost, none or one the Gems tab offers for it (`gem_insurancedata`) for a gem's level-up,
/// one it offers that is the tier's converter for its tier-up, none for the others.
fn fits(request: &UpgradeRequest<'_>, data: &ItemData, content: &WorldContent) -> bool {
    let insured = content
        .gem_insurance
        .offers(request.booster, request.upgrade);
    match (request.upgrade, data) {
        (upgrade_type::ADD_GEM_QUALITY, _) => request.booster.is_empty() || insured,
        (upgrade_type::UPGRADE_GEM_TIER, ItemData::Gem(gem)) => {
            let converter = gems::converter(gem, content);
            insured && converter.iter().any(|m| m.prefab == request.booster)
        }
        (upgrade_type::ADD_GEM_STAT_BONUS, _) => gems::focus(request.booster, content).is_some(),
        (upgrade_type::RESELECT_GEM_STATS, _) => request.booster == gems::CHAOS_SPARK,
        (upgrade_type::MOVE_GEM_UPGRADE, _) => request.booster == gems::CHAOS_FLARE,
        _ => request.booster.is_empty(),
    }
}

/// The values an upgrade works on (check step 2): a rolled piece's or a gem's own, or, for a
/// piece with no stats of its own, its stats rolled at its prefab's rarity and level from its id,
/// so that a preview and the upgrade roll the same, and for a gem with none, the gem made at level
/// 1 of its prefab's tier from its id.
fn upgradable(
    def: &ItemDef,
    item: &Item,
    content: &WorldContent,
) -> Result<ItemData, ForgeRefusal> {
    if !matches!(item.data, ItemData::Plain) {
        return Ok(item.data.clone());
    }
    if let Some(gem) = &def.gem {
        let first = crate::gems::GemSpec {
            level: Some(1),
            ..crate::gems::GemSpec::default()
        };
        let record = content.gem_tiers.get(gem.tier);
        let made = crate::gems::make(def, gem.tier, record, &first, item.id.0);
        return made.map(ItemData::Gem).map_err(|_| ForgeRefusal::Unrolled);
    }
    let level = def.gear.as_ref().ok_or(ForgeRefusal::NotUpgradable)?.level;
    let rarity = crate::gear::effective_rarity(def, &item.data);
    let tuning = &content.data.tuning().gear;
    crate::gear::roll(def, rarity, level, item.id.0, tuning)
        .map(ItemData::Gear)
        .ok_or(ForgeRefusal::Unrolled)
}

/// Whether the item's own rule allows the request's type (check step 5): a piece's
/// ([`gear::allows`]) or a gem's ([`gems::allows`]).
fn allows(
    data: &ItemData,
    def: &ItemDef,
    request: &UpgradeRequest<'_>,
    content: &WorldContent,
) -> bool {
    match data {
        ItemData::Gear(piece) => {
            let upgrade = (request.upgrade, request.owns_aura, request.chaos_event);
            gear::allows(piece, def, upgrade, content)
        }
        ItemData::Gem(gem) => gems::allows(gem, def, request, content),
        ItemData::Plain | ItemData::Fish(_) | ItemData::Reliquary(_) | ItemData::Upgraded(_) => {
            false
        }
    }
}

/// `request`'s upgrade, which the item allows ([`allows`]), done to its values, its draws from the
/// request's seed; the result a gem's answer carries, a level-up's own ([`gems::level`]), else
/// Success (INFERRED).
fn apply(
    data: &mut ItemData,
    def: &ItemDef,
    request: &UpgradeRequest<'_>,
    content: &WorldContent,
) -> i64 {
    let mut dice = Dice(request.seed);
    match data {
        ItemData::Gear(piece) => {
            let upgrade = (request.upgrade, request.owns_aura, request.chaos_event);
            gear::apply(piece, def, upgrade, &mut dice, content);
        }
        ItemData::Gem(gem) if request.upgrade == upgrade_type::ADD_GEM_QUALITY => {
            return gems::level(gem, def, request.booster, &mut dice, content);
        }
        ItemData::Gem(gem) if request.upgrade == upgrade_type::UPGRADE_GEM_TIER => {
            gems::tier_up(gem, content);
        }
        ItemData::Gem(gem) => gems::apply(gem, def, request, &mut dice, content),
        ItemData::Plain | ItemData::Fish(_) | ItemData::Reliquary(_) | ItemData::Upgraded(_) => {}
    }
    gem_upgrade_result::SUCCESS
}

/// What the request's upgrade of the item of `data` costs (FACT, `FUN_1406eb030`; `FUN_1407efe80`,
/// `FUN_1407eff10`, `FUN_14019d330`; [`gems::level_cost`] less `efficiency`, [`gems::converter`]),
/// Improve Stat its focus too (ours, FACT the window lists it).
fn cost(
    request: &UpgradeRequest<'_>,
    (def, data): (&ItemDef, &ItemData),
    offer: Option<&Offer>,
    efficiency: f32,
    content: &WorldContent,
) -> Vec<Material> {
    let upgrades = &content.upgrades;
    let listed = offer.map_or(&[][..], |offer| offer.materials.as_slice());
    match (request.upgrade, data) {
        (upgrade_type::ADD_QUALITY, ItemData::Gear(piece)) => {
            upgrades.cost(piece.rarity, piece.level + 1).to_vec()
        }
        (upgrade_type::INCREASE_RARITY, ItemData::Gear(piece)) => {
            upgrades.cost(piece.rarity + 1, 0).to_vec()
        }
        (upgrade_type::RESELECT_GEM_STATS, ItemData::Gem(gem)) => {
            let tier = content.gem_tiers.get(gem.tier);
            tier.map_or_else(Vec::new, |tier| tier.reroll.clone())
        }
        (upgrade_type::ADD_GEM_QUALITY, ItemData::Gem(gem)) => {
            gems::level_cost(gem, def, request.booster, efficiency, content)
        }
        (upgrade_type::UPGRADE_GEM_TIER, ItemData::Gem(gem)) => {
            gems::converter(gem, content).to_vec()
        }
        (
            upgrade_type::ADD_QUALITY
            | upgrade_type::INCREASE_RARITY
            | upgrade_type::RESELECT_GEM_STATS,
            _,
        ) => Vec::new(),
        (upgrade_type::ADD_GEM_STAT_BONUS, _) => {
            let focus = Material {
                prefab: request.booster.to_owned(),
                count: 1,
            };
            listed.iter().cloned().chain([focus]).collect()
        }
        _ => listed.to_vec(),
    }
}

/// Takes `cost` from `inventory` (check step 7), each material over the containers a craft takes
/// from, as the client counts them (FACT, `FUN_1407ec9c0`; [`Inventory::take_prefab`]).
pub(crate) fn take(
    inventory: &mut Inventory,
    cost: &[Material],
    content: &WorldContent,
) -> Result<InventoryUpdate, ForgeRefusal> {
    let mut update = InventoryUpdate::default();
    for material in cost {
        let count = u64::try_from(material.count).unwrap_or(0);
        if count > 0 {
            let taken = inventory.take_prefab(&material.prefab, count, &content.items);
            update.merge(taken.map_err(|_| ForgeRefusal::Cost)?);
        }
    }
    Ok(update)
}

//! The Loot Collector: the tag set and level an item's yield is looked
//! up by ([`subject`], the yield itself `libretrv_content::tables::DeconstructBook::yields`), whether
//! its window shows the item locked until its player unlocks it ([`lock_default`]), and the
//! collect ([`Registry::deconstruct`]). They read the item as the client sees it: trvd's own
//! values over its prefab's.
//!
//! The window sends its whole queue in one
//! `Deconstruct (list<int> global slot, list<int> count, i64 station)` (FACT, `FUN_140326870`).
//! Each item is checked and collected on its own, all or nothing, as a trash keeping a copy noted
//! [`DECONSTRUCT_REASON`]; failures are answered with [`WorldEvent::DeconstructFailed`], and a
//! locked item ([`Registry::set_lock`]) fails as a blacklisted one. An item whose yield would pass
//! a carry limit ([`crate::item_limits`], a Volatile Geode's Inert Geodes) stays whole and fails
//! as one the bag has no room for (ours). Each collect leaves a 0x214
//! record that `BuyBack` turns back into the item ([`Registry::buy_back`]), kept in memory within
//! data/forge.yaml's limits. A fish is looked up by its version and trophy class
//! ([`subject`]), and a trophy fish yields its wall trophy too (`wall_trophy`); the fish
//! data/fishing.yaml holds back are refused, as their rules pay what waits for a world trvd does
//! not serve.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use libretrv_content::tables::{Deconstructable, ItemDef, Material, item_rarity, rarity_tag};
use libretrv_store::AccountId;
use tracing::debug;

use crate::WorldContent;
use crate::crafting::reaches;
use crate::events::{EntityId, EntityIds, Outgoing, SessionId, WorldEvent};
use crate::forge::{ForgeData, take};
use crate::gear::server_tag;
use crate::geom::Position;
use crate::inventory::{
    ContainerKind, DECONSTRUCT_REASON, FishData, Inventory, InventoryRefusal, InventoryUpdate,
    Item, ItemData, resolve_global,
};
use crate::loot::ItemStack;
use crate::moves::{InventoryError, inventory_events};
use crate::registry::Registry;

/// The bags the window lists, global ranges 0, 1, 4 and 5 (FACT `FUN_140326b20`).
const LISTED: [ContainerKind; 4] = [
    ContainerKind::Adventure,
    ContainerKind::Build,
    ContainerKind::Currency,
    ContainerKind::Geode,
];

/// A collected item's record, 0x214's `DeconstructRecord` (FACT; the form OBSERVED).
#[derive(Clone, Debug, PartialEq)]
pub struct DeconstructRecord {
    /// The item as it was, under a new id (OBSERVED 22 of 22).
    pub item: Item,
    /// How many went.
    pub count: u32,
    /// When, the wall clock's Unix milliseconds.
    pub at: u64,
    /// What one gave, in rule order: what buying it back costs per unit (FACT, the window's cost).
    pub yields: Vec<Material>,
    /// The kind of station that collected it, which alone buys it back (ours).
    pub kind: i64,
}

/// A record added (`Some`) or dropped (`None`), by its key.
pub type RecordChange = (u64, Option<DeconstructRecord>);

/// Every account's records, shared by trvd's registries, one a world (the Loot Collector's
/// Buy Back follows a player to another world); kept while trvd runs.
/// Cheap to clone: the clones share the records.
#[derive(Debug, Clone, Default)]
pub struct SharedLogs(Arc<Mutex<BTreeMap<AccountId, Records>>>);

impl SharedLogs {
    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<AccountId, Records>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// An account's records by key, the keys counting up while trvd runs, so a row the window still
/// shows never names another record (ours).
#[derive(Debug, Default)]
pub(crate) struct Records {
    next: u64,
    held: BTreeMap<u64, DeconstructRecord>,
}

impl Records {
    fn add(&mut self, record: DeconstructRecord) -> RecordChange {
        let key = self.next;
        self.next += 1;
        self.held.insert(key, record.clone());
        (key, Some(record))
    }

    /// Drops, oldest first, the records older than forge.yaml's `log_minutes` at `now` (Unix ms)
    /// and those past its `log_size`.
    fn prune(&mut self, now: u64) -> Vec<RecordChange> {
        let rules = &ForgeData::builtin().deconstruct;
        let since = now.saturating_sub(rules.log_minutes.saturating_mul(60_000));
        let mut dropped = Vec::new();
        loop {
            let held = self.held.len();
            let Some(oldest) = self.held.first_entry() else {
                break;
            };
            if oldest.get().at >= since && held <= rules.log_size {
                break;
            }
            dropped.push((oldest.remove_entry().0, None));
        }
        dropped
    }
}

/// Why an item was not collected: which of `OnDeconstructFailed`'s flags it sets, unknown, none or
/// full (FACT, `FUN_1402495c0` says "full" first, then "unknown", then "does not Loot Collect into
/// anything").
enum Failure {
    Unknown,
    Nothing,
    Full,
}

/// The tag that leaves an item other than gear, a gem, a fish or a mod unlocked (FACT
/// `FUN_140768d80`; the install's flux rocks, rune blocks and some crafting items carry it).
pub const UNLOCKED_TAG: &str = "deconstructUnlocked";

/// The gear, gem, fish and mod item components the lock default tells items apart by (FACT
/// `FUN_140768d80`).
const GEAR: u64 = 0x100;
const GEM: u64 = 0x2d2;
const FISH: u64 = 0x26e;
const MOD: u64 = 0x2be;

/// The key of a gem colour (0x2D2 field 1) in the rules' tags (FACT `FUN_1407e1380`).
fn colour_key(colour: i64) -> Option<&'static str> {
    Some(match colour {
        0 => "$GemElementRed",
        1 => "$GemElementBlue",
        2 => "$GemElementGreen",
        3 => "$GemElementYellow",
        5 => "$GemElementOpal",
        _ => return None,
    })
}

/// Whether the Loot Collector shows `data` of the `def` item locked by default, 0x62 field 22
/// (FACT `FUN_140768d80`): gear and gems from Crystal 1 on, by 0x62 field 20 when the prefab sets
/// it, else by the field 9 trvd sends; never fish or mod items; any other item unless it has
/// [`UNLOCKED_TAG`].
#[must_use]
pub fn lock_default(def: Option<&ItemDef>, data: &ItemData) -> bool {
    let has = |component| def.is_some_and(|def| def.has(component));
    if matches!(data, ItemData::Gear(_) | ItemData::Gem(_)) || has(GEAR) || has(GEM) {
        let rarity = match def.map_or(-1, |def| def.lock_rarity) {
            -1 => rarity(def, data),
            set => set,
        };
        return rarity >= item_rarity::CRYSTAL1;
    }
    let unlocked = def.is_some_and(|def| def.tags.iter().any(|tag| tag == UNLOCKED_TAG));
    !(has(FISH) || has(MOD) || unlocked)
}

/// A fish's tags as the Loot Collector reads them (FACT `FUN_1405ad700`, `FUN_1407db3c0`): each
/// 0xD4 tag as `{tag}_ver{version}`, the version its 0x26E field 2 (the prefab's 0 for a fish
/// without [`ItemData::Fish`], "Fermented"), and for a version-1 trophy `<Rarity>_Basic`,
/// `_Silver` or `_Gold` by its size class; `None` for an item without 0x26E.
fn fish_tags(def: &ItemDef, data: &ItemData) -> Option<Vec<String>> {
    let fish = match data {
        ItemData::Fish(fish) => *fish,
        _ if def.has(FISH) => FishData::default(),
        _ => return None,
    };
    let mut tags: Vec<String> = (def.tags.iter())
        .map(|tag| format!("{tag}_ver{}", fish.version))
        .collect();
    let class = match fish.size {
        1 => Some("Basic"),
        2 => Some("Silver"),
        3 => Some("Gold"),
        _ => None,
    };
    let rarity = item_rarity::name(rarity(Some(def), data));
    if fish.version == 1
        && let (Some(class), Some(rarity)) = (class, rarity)
    {
        tags.push(format!("{rarity}_{class}"));
    }
    Some(tags)
}

/// The wall trophy a trophy fish yields at the Loot Collector beside its rules' yield, one of it
/// where the rules give none (FACT `FUN_1405ad700`, `FUN_1407db2d0`): its `fish/fish` row's for
/// its size class ([`libretrv_content::tables::Fish::trophy`]), whatever its version.
fn wall_trophy<'c>(content: &'c WorldContent, def: &ItemDef, data: &ItemData) -> Option<&'c str> {
    let ItemData::Fish(fish) = data else {
        return None;
    };
    let class = i64::from(fish.size);
    content.fishing.fish.get(&def.path)?.trophy(class)
}

/// The 0x62 field 9 trvd sends: the item's own, else the prefab's.
fn rarity(def: Option<&ItemDef>, data: &ItemData) -> i64 {
    let prefab = || def.map_or(item_rarity::COMMON, |def| def.rarity);
    data.rarity().unwrap_or_else(prefab)
}

/// What the Loot Collector looks `data` of the `def` item up by (FACT `FUN_1405ad700`): its tags
/// with trvd's [`server_tag`] (a fish's each as `{tag}_ver{version}`, a version-1 trophy's
/// `<Rarity>_<Basic|Silver|Gold>` beside them), its rarity's tag, a piece's
/// `stat bonus <its boosts>` and stars, a gem's `tier <n>`, first colour and level, and the slot
/// count of an item with 0x370 as level: its own nodes' (a module's or a companion's upgrades,
/// `crate::geode::stations`; the Forever Home Finder's level), else its prefab's.
#[must_use]
pub fn subject<'a>(def: &'a ItemDef, data: &ItemData) -> Deconstructable<'a> {
    let mut tags = fish_tags(def, data).unwrap_or_else(|| def.tags.clone());
    tags.extend(server_tag(def, data).map(str::to_owned));
    tags.push(rarity_tag(rarity(Some(def), data)));
    let mut level = -1;
    let piece = match data {
        ItemData::Gear(gear) => Some((gear.level, &gear.rolls)),
        _ => def.gear.as_ref().map(|gear| (gear.level, &gear.rolls)),
    };
    if let Some((stars, rolls)) = piece {
        let boosts: i64 = rolls.iter().map(|roll| roll.boosts).sum();
        tags.push(format!("stat bonus {boosts}"));
        level = stars;
    }
    if let Some(gem) = &def.gem {
        let (tier, at) = match data {
            ItemData::Gem(own) => (own.tier, own.level),
            _ => (gem.tier, gem.level),
        };
        tags.push(format!("tier {tier}"));
        tags.extend(
            gem.colours
                .first()
                .and_then(|c| colour_key(*c))
                .map(str::to_owned),
        );
        level = at;
    }
    Deconstructable {
        path: &def.path,
        item_type: def.item_type,
        collection: def.collection,
        tags,
        level: def.slot_count.map_or(level, |prefab| match data {
            ItemData::Upgraded(own) => i64::try_from(own.nodes.len()).unwrap_or(i64::MAX),
            _ => prefab,
        }),
    }
}

impl Registry {
    /// `Deconstruct` of `session`'s player (module docs): each of `items`, a global slot and a
    /// count, collected at the station the host found, or failed for `None`; `now` the wall clock's
    /// Unix milliseconds.
    ///
    /// # Errors
    ///
    /// [`InventoryError::NotInWorld`].
    pub fn deconstruct(
        &mut self,
        session: SessionId,
        items: &[(i64, i64)],
        station: Option<(Position, i64)>,
        now: u64,
    ) -> Result<Vec<Outgoing>, InventoryError> {
        let player = self.player(session).ok_or(InventoryError::NotInWorld)?;
        let (content, ids) = (Arc::clone(self.content()), self.entity_ids().clone());
        let station = station.filter(|(stands, _)| reaches(player.position, *stands, &content));
        let (entity, account) = (player.entity, player.account);
        let mut inventory = player.inventory.clone();
        let mut log = self.take_log(account);
        let (mut update, mut changes) = (InventoryUpdate::default(), Vec::new());
        let (mut collected, mut unknown, mut full) = (0, false, false);
        let unlimited = self.unlimited(account);
        let room = |inventory: &Inventory, prefab: &str| {
            let held = crate::item_limits::kept(inventory, prefab);
            let expansion = self.expansion(account, prefab);
            let room = self.item_limits().room(prefab, held, expansion);
            room.filter(|_| !unlimited)
        };
        for &item in items {
            let mut tried = inventory.clone();
            let done = station.ok_or(Failure::Unknown).and_then(|(_, kind)| {
                collect(&mut tried, item, kind, (&content, &ids, &room), now)
            });
            match done {
                Ok((change, record)) => {
                    inventory = tried;
                    update.merge(change);
                    changes.push(log.add(record));
                    collected += 1;
                }
                Err(Failure::Unknown) => unknown = true,
                Err(Failure::Full) => full = true,
                Err(Failure::Nothing) => {}
            }
        }
        changes.extend(log.prune(now));
        let mut events = self.told(session, account, (inventory, update), (log, changes));
        if usize::try_from(collected) != Ok(items.len()) {
            let failed = WorldEvent::DeconstructFailed {
                player: entity,
                collected,
                unknown,
                full,
            };
            events.push(Outgoing::new(session, failed));
        }
        Ok(events)
    }

    /// `BuyBack` of `session`'s player (module docs): each of `picks`, a record's key and a count
    /// at least the record's (the client asks 1000 for one piece), bought back whole or not at
    /// all at the station the host found; `now` the wall clock's Unix
    /// milliseconds.
    ///
    /// # Errors
    ///
    /// [`InventoryError::NotInWorld`].
    pub fn buy_back(
        &mut self,
        session: SessionId,
        picks: &[(i64, i64)],
        station: Option<(Position, i64)>,
        now: u64,
    ) -> Result<Vec<Outgoing>, InventoryError> {
        let player = self.player(session).ok_or(InventoryError::NotInWorld)?;
        let (content, ids) = (Arc::clone(self.content()), self.entity_ids().clone());
        let station = station.filter(|(stands, _)| reaches(player.position, *stands, &content));
        let (entity, account) = (player.entity, player.account);
        let mut inventory = player.inventory.clone();
        let mut log = self.take_log(account);
        let (mut update, mut changes) = (InventoryUpdate::default(), log.prune(now));
        let mut bought = 0;
        debug!(?picks, ?station, held = log.held.len(), "a Buy Back asked");
        for &(key, count) in picks {
            let key = u64::try_from(key).unwrap_or(u64::MAX);
            // The client's count is not the record's: it asks 1000 for a record of one piece
            // (OBSERVED on the rig); a record is bought back whole, for any count that covers it.
            let record = log.held.get(&key).filter(|record| {
                station.is_some_and(|(_, kind)| kind == record.kind)
                    && i64::from(record.count) <= count
            });
            let mut tried = inventory.clone();
            let at = i64::try_from(now).unwrap_or(0);
            let restored = record.map(|record| restore(&mut tried, record, &content, (&ids, at)));
            let Some(Some(change)) = restored else {
                continue;
            };
            inventory = tried;
            update.merge(change);
            log.held.remove(&key);
            changes.push((key, None));
            bought += 1;
        }
        let mut events = self.told(session, account, (inventory, update), (log, changes));
        if usize::try_from(bought) != Ok(picks.len()) {
            let failed = WorldEvent::BuyBackFailed {
                player: entity,
                bought,
            };
            events.push(Outgoing::new(session, failed));
        }
        Ok(events)
    }

    /// `account`'s records at `now` (Unix ms), those past forge.yaml's limits dropped: its own
    /// entity's 0x214 at its entry.
    pub fn deconstruct_log(
        &mut self,
        account: AccountId,
        now: u64,
    ) -> Vec<(u64, DeconstructRecord)> {
        let mut logs = self.logs.lock();
        let Some(log) = logs.get_mut(&account) else {
            return Vec::new();
        };
        log.prune(now);
        let held = log.held.iter();
        held.map(|(&key, record)| (key, record.clone())).collect()
    }

    /// `account`'s records, taken out until [`Registry::told`] puts them back.
    fn take_log(&self, account: AccountId) -> Records {
        self.logs.lock().remove(&account).unwrap_or_default()
    }

    /// Puts `account`'s `log` and its player's `inventory` back after a collect or a Buy Back of
    /// `session`, the players present told as of any inventory change, the player's own change
    /// carrying the records' `changes` ([`WorldEvent::Deconstructed`]).
    fn told(
        &mut self,
        session: SessionId,
        account: AccountId,
        (inventory, update): (Inventory, InventoryUpdate),
        (log, changes): (Records, Vec<RecordChange>),
    ) -> Vec<Outgoing> {
        let held = log.held.len();
        self.logs.lock().insert(account, log);
        let Some(player) = self.player_mut(session) else {
            return Vec::new();
        };
        player.inventory = inventory;
        let entity = player.entity;
        self.note_inventory(account, &update, None);
        let others = self.located(session).map_or_else(
            |_| Vec::new(),
            |(_, instance)| instance.sessions().filter(|&to| to != session).collect(),
        );
        let (player, log) = (entity, changes);
        let own = WorldEvent::Deconstructed {
            player,
            update: update.clone(),
            log,
            held,
        };
        let mut events = inventory_events(session, entity, update, others);
        match events.first_mut() {
            Some(first) => first.event = own,
            None => events.push(Outgoing::new(session, own)),
        }
        events
    }

    /// `SetDeconstructLocked` of `session`'s player: the item `item`, which it holds in a bag the
    /// window lists, locked or unlocked ([`Inventory::set_locked`]), the players present told as of
    /// any inventory change (OBSERVED: the slot patched in place).
    ///
    /// # Errors
    ///
    /// [`InventoryError::NotInWorld`], and [`InventoryRefusal::NoItem`] for an item the player
    /// does not hold there.
    pub fn set_lock(
        &mut self,
        session: SessionId,
        item: i64,
        locked: bool,
    ) -> Result<Vec<Outgoing>, InventoryError> {
        let content = Arc::clone(self.content());
        let player = self.player_mut(session).ok_or(InventoryError::NotInWorld)?;
        let held = u64::try_from(item).ok().map(EntityId);
        let held = held.and_then(|id| player.inventory.find(id));
        let held = held.filter(|(bag, ..)| LISTED.contains(bag));
        let (kind, at, _) = held.ok_or(InventoryRefusal::NoItem)?;
        let inventory = &mut player.inventory;
        let update = inventory.set_locked(kind, at, locked, &content.items)?;
        let account = player.account;
        self.note_inventory(account, &update, None);
        Ok(self.gear_outcome(session, update, &[]))
    }
}

/// Collects the item `(slot, count)` of `inventory` at a station of `kind` (module docs): the
/// count goes ([`Inventory::destroy`]) and its yield × count comes ([`Inventory::add`]), with its
/// record.
fn collect(
    inventory: &mut Inventory,
    (slot, count): (i64, i64),
    kind: i64,
    (content, ids, room): (&WorldContent, &EntityIds, &Room<'_>),
    now: u64,
) -> Result<(InventoryUpdate, DeconstructRecord), Failure> {
    let (bag, at) = resolve_global(slot)
        .filter(|(bag, _)| LISTED.contains(bag))
        .ok_or(Failure::Unknown)?;
    let held = inventory.container(bag).and_then(|bag| bag.get(at));
    let held = held.ok_or(Failure::Unknown)?;
    let count = u32::try_from(count)
        .ok()
        .filter(|count| (1..=held.count).contains(count));
    let count = count.ok_or(Failure::Unknown)?;
    let def = content
        .items
        .get(&held.item.prefab)
        .ok_or(Failure::Unknown)?;
    let default = || lock_default(Some(def), &held.item.data);
    let locked = held.item.locked.unwrap_or_else(default);
    if content.deconstruct.blacklisted(&def.path) || locked {
        return Err(Failure::Unknown);
    }
    let mut yields = content
        .deconstruct
        .yields(&subject(def, &held.item.data), kind);
    if let Some(trophy) = wall_trophy(content, def, &held.item.data)
        && !yields.iter().any(|had| had.prefab == trophy)
    {
        let prefab = trophy.to_owned();
        yields.push(Material { prefab, count: 1 });
    }
    if yields.is_empty() {
        return Err(Failure::Nothing);
    }
    // A yield past its carry limit (an Inert Geode's from a Volatile Geode) keeps the item
    // whole: it fails as a full bag's (ours; the Collector's carry check is UNKNOWN).
    let mut owed: BTreeMap<String, u64> = BTreeMap::new();
    for material in &yields {
        let total = u64::try_from(material.count).unwrap_or(0) * u64::from(count);
        *owed
            .entry(material.prefab.to_ascii_lowercase())
            .or_default() += total;
    }
    if (owed.iter())
        .any(|(prefab, &total)| room(inventory, prefab).is_some_and(|room| total > room))
    {
        return Err(Failure::Full);
    }
    let record = DeconstructRecord {
        item: held.item.clone_as(ids.next()),
        count,
        at: now,
        yields: yields.clone(),
        kind,
    };
    let items = &content.items;
    let mut update = inventory
        .destroy(bag, at, count, DECONSTRUCT_REASON, items, ids, now / 1000)
        .map_err(|_| Failure::Unknown)?;
    for material in yields {
        let total = u32::try_from(material.count)
            .ok()
            .and_then(|n| n.checked_mul(count));
        let stack = ItemStack::new(material.prefab, total.ok_or(Failure::Full)?);
        let at = i64::try_from(now).unwrap_or(0);
        let added = inventory.add(&stack, items, ids, at).map_err(|refusal| {
            if refusal == InventoryRefusal::UnknownItem {
                lacking(&stack.prefab);
            }
            Failure::Full
        })?;
        update.merge(added);
    }
    Ok((update, record))
}

/// How many more of a prefab the player may carry, its inventory as it stands
/// ([`crate::item_limits`]); `None` for no limit.
type Room<'a> = dyn Fn(&Inventory, &str) -> Option<u64> + 'a;

/// Logs, the first time for each prefab, a yield the item catalog lacks (section 2.3).
fn lacking(prefab: &str) {
    static LOGGED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    if LOGGED
        .lock()
        .is_ok_and(|mut logged| logged.insert(prefab.to_owned()))
    {
        debug!(%prefab, "a Loot Collector yield the item catalog lacks");
    }
}

/// Buys `record` back into `inventory` (module docs): its yield × its count goes ([`take`]) and
/// its item comes ([`Inventory::add`] at `now`), its decay statuses as they were.
fn restore(
    inventory: &mut Inventory,
    record: &DeconstructRecord,
    content: &WorldContent,
    (ids, now): (&EntityIds, i64),
) -> Option<InventoryUpdate> {
    let count = i64::from(record.count);
    let cost: Vec<Material> = record
        .yields
        .iter()
        .map(|material| Material {
            prefab: material.prefab.clone(),
            count: material.count.saturating_mul(count),
        })
        .collect();
    let mut update = take(inventory, &cost, content).ok()?;
    let item = &record.item;
    let stack = ItemStack::new(item.prefab.clone(), record.count).with_data(item.data.clone());
    let stack = stack.with_decay(item.decay.clone());
    let added = inventory.add(&stack, &content.items, ids, now);
    update.merge(added.ok()?);
    Some(update)
}

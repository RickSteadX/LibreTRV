//! The suit loadout (G8a): which module, companion and reliquary each suit slot type binds, the
//! upgrades of the bound modules, the Space Expander's second reliquary slot.
//!
//! - **The list.** An account keeps its tool choices (types 42-44) and its reliquary slots in its
//!   profile's `extra` under loadout.yaml's `store_key` ([`Suit`]); the companion and the
//!   reliquaries are the contents of 0x3AA (FACT, gap-2-11 §3). `SelectModuleForSlot` ([`choose`])
//!   takes the authority's masks (FACT `FUN_140671910`): an item of type 40 is asked for 40; a fixed
//!   type, asked or held, is refused (`SlotFixed`); 49 needs the second slot (`SlotLocked`); the
//!   list keeps `tool_list_len`, the oldest going; a module chosen for 42 out of 43 (or the
//!   reverse) leaves its old type empty, no swap. The item at the slot is not required.
//! - **Store always, bind near Pell.** A tool choice is stored in every world. In a cave its rebind
//!   follows `answer_ms` later only with Pell (the one 0x396 holder) within `holder_r` (FACT
//!   `FUN_1406707d0`); far from him nothing is told and the next entry binds it. A companion or a
//!   reliquary moves into 0x3AA in the hub at once, in a cave only near Pell.
//! - **Entry** (`joining`, [`bind`]): the stored list binds what is still a module; each empty
//!   `auto_fill` type takes the first module of the DiscoveryInventory in slot order whose own type
//!   it is (FACT `FUN_140670480`; INFERRED that the fill joins the list); each empty 0x3AA type of
//!   `equipped` (49 with the second slot) the GeodeInventory item of that type with the highest
//!   rarity. Then the bound modules' upgrades apply (below). The own entity shows each bound
//!   0x374 item's 0x82 and 0x382 over its prefab ([`entry_modules`]; OBSERVED entry.md §7.2, the
//!   official entry carries them); the first tick after the client has loaded puts the upgrades'
//!   effects on and tells nothing of the items that did not change.
//! - **Upgrades** of each bound module (its 0x370 nodes, `prefabs/upgrade/upgrades`, FACT): `stats`
//!   rows on the sheet ([`Source::Modules`]), `upgradablevalues` as the item's 0x382 entries
//!   (keys 0, 1, ... in node order, the item its source; INFERRED), the omni tool's into
//!   [`super::gather::OmniMods`], `effects` put on as the server's own ([`super::drain::put_on`]),
//!   `upgradeTags` for their readers ([`tags`]). The companion's (46) are G8b's
//!   (`super::companion`): its rows join the answer's 0x0E, its module effects' values the
//!   modules' 0x382 entries after their own, its follower's swap goes before the answer.
//! - **The answer** of a rebind, one own update ([`LoadoutEvent::Bound`]): the bags' moves, the
//!   0x374 items whose 0x82 or 0x382 changed, 0x84 f0 of the types asked and those that changed,
//!   then 0x0E: the module rows that changed and ArmorMods told again, under new keys at a visit's
//!   first and as they are after ([`crate::stats::StatSheet::renew`]; OBSERVED gap-2-11 §5).
//! - **Space Expander** ([`unlock_next_slot`]): below `needs` slots, an item of the install's
//!   `unlockers` list is taken and the count rises (FACT `FUN_140672050`); else `NotUnlocker`.
//! - **Boots**: a thrust spends nothing without boots, and each `thrustEnergyUsePerSecond_tier<n>`
//!   of their upgrades scales the rate in cave tier n ([`thrust_factor`]; FACT the names, INFERRED
//!   the tier from WIKI "halves N-Charge cost in Tier 1/2/3").
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::binfab::{self, Object, Value};
use libretrv_content::tables::{Modifier, UPGRADES_DIR};
use libretrv_store::{AccountId, Store};
use serde::{Deserialize, Serialize};

use super::Refusal;
use crate::content::WorldContent;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::instance::Instance;
use crate::inventory::{ContainerKind, Inventory, InventoryUpdate, global_slot, resolve_global};
use crate::moves::inventory_events;
use crate::registry::Registry;
use crate::stats::{Source, StatChange};

/// data/geode/loadout.yaml (module docs; each value's mark is the file's).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoadoutData {
    /// Where its values come from.
    pub src: String,
    /// The types a choice may ask for, −1 for none.
    pub selectable: Vec<i64>,
    /// The types bound by the item alone, never chosen.
    pub fixed: Vec<i64>,
    /// The type an item of it is always asked for.
    pub forced: i64,
    /// The omni tool's type, whose values the gathering reads.
    pub omni: i64,
    /// The tool types the list holds.
    pub tools: Vec<i64>,
    /// The list's most entries.
    pub tool_list_len: usize,
    /// The tool types an entry fills when empty.
    pub auto_fill: Vec<i64>,
    /// Pell's reach for a rebind.
    pub holder_r: f32,
    /// A rebind's delay.
    pub answer_ms: u64,
    /// The second reliquary slot.
    pub reliquary2: Reliquary2,
    /// The 0x3AA slot of each type it holds.
    pub equipped: BTreeMap<i64, usize>,
    /// The reliquary slots before any Space Expander.
    pub slots: i64,
    /// The install's list of the items `UnlockNextSlot` takes.
    pub unlockers: String,
    /// The profile `extra` key of a [`Suit`].
    pub store_key: String,
}

/// The second reliquary slot's type and the slots it needs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reliquary2 {
    /// Its slot type.
    pub slot_type: i64,
    /// The reliquary slots (0x35C f5) it needs.
    pub needs: i64,
}

fn data() -> &'static LoadoutData {
    &super::GeodeData::builtin().loadout
}

/// One `upgradablevalues` entry: a 0x382 `UpgradableModData` {f0 name, f1 op, f2 amount}.
#[derive(Debug, Clone, PartialEq)]
pub struct UpgradeValue {
    /// The named value.
    pub name: String,
    /// The operation (1 Add, 4 Multiply).
    pub op: i64,
    /// The amount.
    pub amount: f32,
}

/// What one upgrade node gives, a `compound`'s parts flattened (FACT the install's records).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NodeGrant {
    /// `effects`: prefabs put on while bound.
    pub effects: Vec<String>,
    /// `upgradablevalues`: the item's 0x382 entries.
    pub values: Vec<UpgradeValue>,
    /// `stats`: rows on the sheet.
    pub stats: Vec<Modifier>,
    /// `upgradeTags`.
    pub tags: Vec<String>,
}

/// The install's suit content (module docs).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SuitContent {
    /// Each upgrade node by id (`prefabs/upgrade/upgrades`, the progression systems' aside).
    pub grants: BTreeMap<String, NodeGrant>,
    /// The items `UnlockNextSlot` takes.
    pub unlockers: Vec<String>,
}

/// [`SuitContent`] from `install`; what does not read is left out.
pub(crate) fn read_suit(install: &libretrv_content::Install) -> SuitContent {
    let mut grants = BTreeMap::new();
    if let Ok(entries) = install.entries(&format!("{UPGRADES_DIR}/*.binfab")) {
        let entries = entries.filter(|entry| !entry.name().starts_with("progression_"));
        for (_, bytes) in install.scan(entries) {
            if let Ok(bytes) = bytes {
                read_grants(&bytes, &mut grants);
            }
        }
    }
    let unlockers = install.read(&data().unlockers).ok();
    let unlockers = unlockers.map(|bytes| {
        let doc = binfab::parse_sections(&bytes);
        let root = doc.root().and_then(|root| root.items(0).map(strings));
        root.unwrap_or_default()
    });
    SuitContent {
        grants,
        unlockers: unlockers.unwrap_or_default(),
    }
}

/// The nodes of one upgrades file: its root's field 0, a map of node id to record.
fn read_grants(bytes: &[u8], grants: &mut BTreeMap<String, NodeGrant>) {
    let doc = binfab::parse_sections(bytes);
    let Some(Value::StringMap { entries, .. }) = doc.root().and_then(|root| root.get(0)) else {
        return;
    };
    for (id, value) in entries {
        let mut grant = NodeGrant::default();
        if let Some(record) = merged(value) {
            add_record(&record, &mut grant);
        }
        grants.insert(String::from_utf8_lossy(id).into_owned(), grant);
    }
}

/// A record's fields over all its sections.
fn merged<'a>(value: &Value<'a>) -> Option<Object<'a>> {
    let sections = value.as_sections()?;
    let fields = sections.iter().flat_map(|s| s.fields.iter().cloned());
    Some(Object {
        fields: fields.collect(),
    })
}

/// One record: field 0 its kind, then a second field 0 its list (FACT).
fn add_record(record: &Object<'_>, grant: &mut NodeGrant) {
    let mut zeros = record.fields.iter().filter(|field| field.number == 0);
    let kind = zeros.next().and_then(|field| field.value.as_str());
    let list = zeros.next().and_then(|field| field.value.as_items());
    let list = list.unwrap_or_default();
    let objects = || list.iter().filter_map(|item| item.as_sections()?.first());
    match kind.unwrap_or_default() {
        "effects" => grant.effects.extend(strings(list)),
        "upgradeTags" => grant.tags.extend(strings(list)),
        "stats" => grant.stats.extend(objects().map(Modifier::read)),
        "upgradablevalues" => grant.values.extend(objects().map(|value| UpgradeValue {
            name: value.str(0).unwrap_or_default().to_owned(),
            op: value.get(1).and_then(Value::as_zigzag).unwrap_or(-1),
            amount: value.get(2).and_then(Value::as_f32).unwrap_or_default(),
        })),
        "compound" => {
            for part in list.iter().filter_map(merged) {
                add_record(&part, grant);
            }
        }
        _ => {}
    }
}

fn strings(list: &[Value<'_>]) -> Vec<String> {
    let texts = list.iter().filter_map(Value::as_str);
    texts.map(str::to_owned).collect()
}

/// An account's stored loadout (module docs).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Suit {
    /// The tool choices, oldest first.
    #[serde(default)]
    pub selected: Vec<Choice>,
    /// The reliquary slots, 0x35C f5.
    #[serde(default = "start_slots")]
    pub reliquary_slots: i64,
}

/// One tool choice: a slot type and the global slot of its module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    /// The slot type.
    #[serde(rename = "type")]
    pub slot_type: i64,
    /// The module's global slot.
    pub item: i64,
}

fn start_slots() -> i64 {
    data().slots
}

impl Default for Suit {
    fn default() -> Self {
        Self {
            selected: Vec::new(),
            reliquary_slots: start_slots(),
        }
    }
}

impl Suit {
    /// `account`'s loadout; the default when it has none or it does not read (logged).
    #[must_use]
    pub fn load(store: &mut Store, account: AccountId) -> Self {
        let key = &data().store_key;
        match store.profile().extra(account, key) {
            Ok(Some(stored)) => Self::deserialize(stored).unwrap_or_else(|error| {
                tracing::warn!(%account, %error, "a stored suit loadout does not read");
                Self::default()
            }),
            Ok(None) => Self::default(),
            Err(error) => {
                tracing::warn!(%account, %error, "a suit loadout could not be read");
                Self::default()
            }
        }
    }

    /// Writes it as `account`'s (logged when it fails).
    pub fn save(&self, store: &mut Store, account: AccountId) {
        let Ok(value) = serde_json::to_value(self) else {
            return;
        };
        let key = data().store_key.as_str();
        if let Err(error) = store.profile().set_extras(account, &[(key, &value)]) {
            tracing::warn!(%account, %error, "a suit loadout could not be written");
        }
    }

    /// The type the list gives `global`, if any.
    fn type_of(&self, global: i64) -> Option<i64> {
        let found = self.selected.iter().find(|choice| choice.item == global);
        found.map(|choice| choice.slot_type)
    }

    /// `global` chosen for the tool type `asked` (−1 for none): the occupant's entry and the
    /// item's go, the new one comes, the oldest past the cap go (FACT `FUN_1406717d0`,
    /// `FUN_140670150`, `FUN_140671700`).
    fn choose_tool(&mut self, asked: i64, global: i64) {
        let cap = data().tool_list_len;
        self.selected
            .retain(|choice| choice.slot_type != asked && choice.item != global);
        if asked != -1 {
            self.selected.push(Choice {
                slot_type: asked,
                item: global,
            });
        }
        while self.selected.len() > cap {
            self.selected.remove(0);
        }
    }
}

/// A suit loadout's own update (module docs).
#[derive(Debug, Clone, PartialEq)]
pub enum LoadoutEvent {
    /// A rebind's answer, one own update of `player` in this order.
    Bound {
        /// The player entity.
        player: EntityId,
        /// Its bags' moves (a companion or reliquary choice).
        update: InventoryUpdate,
        /// The DiscoveryInventory's size, for its delta's count.
        modules_size: usize,
        /// Its 0x374 items whose 0x82 or 0x382 changed.
        modules: Vec<ModulePatch>,
        /// 0x84 f0: slot type and global slot.
        bindings: Vec<(usize, i64)>,
        /// Its 0x0E change.
        stats: StatChange,
    },
    /// A Space Expander used: the bag's change and 0x35C f5.
    Slots {
        /// The player entity.
        player: EntityId,
        /// Its bag's change.
        update: InventoryUpdate,
        /// The reliquary slots now.
        slots: i64,
    },
}

/// One 0x374 item's change: its 0x82 type and its 0x382 entries.
#[derive(Debug, Clone, PartialEq)]
pub struct ModulePatch {
    /// Its DiscoveryInventory slot.
    pub slot: usize,
    /// The item, the entries' source (f3).
    pub item: EntityId,
    /// 0x82 f0, when it changed.
    pub slot_type: Option<i64>,
    /// 0x382 keys removed.
    pub removed: Vec<u64>,
    /// 0x382 entries set, by key.
    pub values: Vec<(u64, UpgradeValue)>,
}

/// Every player's loadout in a cave.
#[derive(Debug, Clone, Default)]
pub struct Loadouts {
    players: BTreeMap<SessionId, Live>,
}

/// One player's loadout in its cave.
#[derive(Debug, Clone)]
struct Live {
    /// The stored list, as it stands.
    suit: Suit,
    /// 0x84 f0[40..50] as last told of the list's types (42-44, 49).
    bound: [i64; 10],
    /// The 0x374 items as the client holds them, where that is not their prefab's.
    shown: BTreeMap<usize, Shown>,
    /// The upgrade effects put on.
    worn: Vec<String>,
    /// Whether ArmorMods was told again this visit.
    renewed: bool,
    /// Whether the first tick after the load told the items.
    dressed: bool,
    /// The rebinds due: when, the types asked, the bags' moves.
    due: Vec<(Instant, Vec<i64>, InventoryUpdate)>,
}

/// A 0x374 item as shown.
#[derive(Debug, Clone, Default, PartialEq)]
struct Shown {
    slot_type: i64,
    values: Vec<UpgradeValue>,
}

/// The loadout of `session` in `registry`'s cave, if it is in one.
fn live_mut(registry: &mut Registry, session: SessionId) -> Option<&mut Live> {
    let instance = registry.located_mut(session).ok()?;
    instance.geode.as_mut()?.loadout.players.get_mut(&session)
}

fn live(instance: &Instance, session: SessionId) -> Option<&Live> {
    instance.geode.as_ref()?.loadout.players.get(&session)
}

/// The prefab slot type of `def`'s item, −1 without one.
fn own_type(content: &WorldContent, prefab: &str) -> i64 {
    let def = content.items.get(prefab);
    let equip = def.and_then(|def| def.equip.as_ref());
    equip.map_or(-1, |equip| equip.slot_type)
}

/// The DiscoveryInventory's modules: slot, global, item id, prefab type, upgrades.
fn modules(inventory: &Inventory, content: &WorldContent) -> Vec<(usize, i64, EntityId, i64)> {
    let Some(container) = inventory.container(ContainerKind::Discovery) else {
        return Vec::new();
    };
    let slots = container.slots().enumerate();
    let held = slots.filter_map(|(at, slot)| Some((at, slot?)));
    held.filter_map(|(at, slot)| {
        let global = global_slot(ContainerKind::Discovery, at)?;
        let own = own_type(content, &slot.item.prefab);
        Some((at, global, slot.item.id, own))
    })
    .collect()
}

/// Whether the module at `global` may take a tool type: a DiscoveryInventory item of no fixed
/// type.
fn is_tool(inventory: &Inventory, content: &WorldContent, global: i64) -> bool {
    let Some((ContainerKind::Discovery, _)) = resolve_global(global) else {
        return false;
    };
    let Some(slot) = inventory.at_global(global) else {
        return false;
    };
    let own = own_type(content, &slot.item.prefab);
    own != -1 && !data().fixed.contains(&own)
}

/// 0x84 f0[40..50] of the list's types: each still a module, the second reliquary with its slot.
fn list_bindings(inventory: &Inventory, content: &WorldContent, suit: &Suit) -> [i64; 10] {
    let data = data();
    let mut bound = [-1; 10];
    for choice in &suit.selected {
        let at = usize::try_from(choice.slot_type - 40).ok();
        let at = at.filter(|_| data.tools.contains(&choice.slot_type));
        if let Some(at) = at.filter(|_| is_tool(inventory, content, choice.item)) {
            bound[at] = choice.item;
        }
    }
    let second = data.reliquary2;
    if suit.reliquary_slots >= second.needs
        && let Some(&slot) = data.equipped.get(&second.slot_type)
        && let Some(container) = inventory.container(ContainerKind::Modules)
        && container.get(slot).is_some()
        && let (Some(at), Some(global)) = (
            usize::try_from(second.slot_type - 40).ok(),
            global_slot(ContainerKind::Modules, slot),
        )
    {
        bound[at] = global;
    }
    bound
}

/// The global slot of each bound module's type: the fixed ones by prefab type, the list's.
fn all_bound(inventory: &Inventory, content: &WorldContent, list: &[i64; 10]) -> Vec<(i64, i64)> {
    let mut bound = Vec::new();
    let held = modules(inventory, content);
    for &fixed in &data().fixed {
        let found = held.iter().find(|(.., own)| *own == fixed);
        if let Some(&(_, global, ..)) = found {
            bound.push((fixed, global));
        }
    }
    for (at, &global) in list.iter().enumerate() {
        if global != -1 {
            bound.push((40 + at as i64, global));
        }
    }
    bound
}

/// The grants of `item`'s upgrade nodes, in node order.
fn grants_of<'c>(content: &'c WorldContent, nodes: &[String]) -> Vec<&'c NodeGrant> {
    let grants = &content.suit.grants;
    nodes.iter().filter_map(|node| grants.get(node)).collect()
}

/// What the bound modules of `inventory` give: their 0x374 items as shown, their rows, their
/// effects, their omni values.
#[derive(Debug, Default)]
struct Applied {
    shown: BTreeMap<usize, Shown>,
    rows: Vec<Modifier>,
    effects: Vec<String>,
    omni: super::gather::OmniMods,
}

fn applied(inventory: &Inventory, content: &WorldContent, list: &[i64; 10]) -> Applied {
    let bound = all_bound(inventory, content, list);
    let mut out = Applied::default();
    let Some(container) = inventory.container(ContainerKind::Discovery) else {
        return out;
    };
    for (at, global, _, own) in modules(inventory, content) {
        let Some(slot) = container.get(at) else {
            continue;
        };
        let bound_as = bound.iter().find(|(_, held)| *held == global);
        let Some(&(slot_type, _)) = bound_as else {
            continue;
        };
        let grants = grants_of(content, slot.item.data.upgrades());
        let values: Vec<UpgradeValue> = grants.iter().flat_map(|g| g.values.clone()).collect();
        for grant in &grants {
            out.rows.extend(grant.stats.iter().cloned());
            out.effects.extend(grant.effects.iter().cloned());
        }
        if own == data().omni {
            out.omni = omni_mods(&values);
        }
        if slot_type != own || !values.is_empty() {
            out.shown.insert(at, Shown { slot_type, values });
        }
    }
    // The companion's module effects' values after each module's own (G8b).
    let added = super::companion::module_values(inventory, content);
    for (at, _, _, own) in modules(inventory, content) {
        let Some(slot) = container.get(at) else {
            continue;
        };
        let mine = added
            .iter()
            .filter(|(module, _)| *module == slot.item.prefab);
        for (_, value) in mine {
            let shown = out.shown.entry(at).or_insert_with(|| Shown {
                slot_type: own,
                values: Vec::new(),
            });
            shown.values.push(value.clone());
        }
    }
    out
}

/// The omni tool's values as [`super::gather::OmniMods`]: each name's Adds summed.
fn omni_mods(values: &[UpgradeValue]) -> super::gather::OmniMods {
    let sum = |name: &str| {
        let named = values.iter().filter(|v| v.name == name && v.op == 1);
        named.map(|v| v.amount).sum()
    };
    super::gather::OmniMods {
        hardness: sum("hardness"),
        radius: sum("radius"),
        max_range: sum("maxRange"),
        use_cost: sum("useCost"),
    }
}

/// The patches from `old` to `new` of the items of `inventory` (module docs).
fn patches(
    inventory: &Inventory,
    content: &WorldContent,
    old: &BTreeMap<usize, Shown>,
    new: &BTreeMap<usize, Shown>,
) -> Vec<ModulePatch> {
    let mut out = Vec::new();
    for (at, _, item, own) in modules(inventory, content) {
        let default = Shown {
            slot_type: own,
            values: Vec::new(),
        };
        let (was, now) = (
            old.get(&at).unwrap_or(&default),
            new.get(&at).unwrap_or(&default),
        );
        if was == now {
            continue;
        }
        let keys = |n: usize| 0..u64::try_from(n).unwrap_or(0);
        let (removed, values) = if was.values == now.values {
            (Vec::new(), Vec::new())
        } else {
            let removed = keys(was.values.len()).skip(now.values.len()).collect();
            (
                removed,
                keys(now.values.len()).zip(now.values.clone()).collect(),
            )
        };
        out.push(ModulePatch {
            slot: at,
            item,
            slot_type: (was.slot_type != now.slot_type).then_some(now.slot_type),
            removed,
            values,
        });
    }
    out
}

/// `session`'s player joins `registry`'s world: in a cave, its stored list read, its empty types
/// filled (module docs) and kept, the companion and reliquaries it fills moved into 0x3AA. Before
/// the cave's join hooks (`Registry::join`).
pub(crate) fn joining(registry: &mut Registry, store: &mut Store, session: SessionId) {
    let in_cave = registry.located(session).is_ok_and(|(_, instance)| {
        instance.geode.is_some() && instance.sim.world_type == super::WORLD_TYPE
    });
    let Some(player) = registry.player(session).filter(|_| in_cave) else {
        return;
    };
    let data = data();
    let account = player.account;
    let content = Arc::clone(registry.content());
    let stored = Suit::load(store, account);
    let mut suit = stored.clone();
    let inventory = &player.inventory;
    suit.selected
        .retain(|choice| is_tool(inventory, &content, choice.item));
    for &fill in &data.auto_fill {
        if suit.selected.iter().any(|choice| choice.slot_type == fill) {
            continue;
        }
        let free = modules(inventory, &content)
            .into_iter()
            .find(|&(_, global, _, own)| own == fill && suit.type_of(global).is_none());
        if let Some((_, global, ..)) = free {
            suit.choose_tool(fill, global);
        }
    }
    let update = fill_equipped(registry, session, &suit, &content);
    if !update.is_empty() {
        let quick = registry.quick_slots_of(session, &update);
        registry.note_inventory(account, &update, quick);
    }
    if suit != stored {
        suit.save(store, account);
    }
    let bound = registry.player(session).map_or([-1; 10], |player| {
        list_bindings(&player.inventory, &content, &suit)
    });
    if let Ok(instance) = registry.located_mut(session)
        && let Some(cave) = instance.geode.as_mut()
    {
        let live = Live {
            suit,
            bound,
            shown: BTreeMap::new(),
            worn: Vec::new(),
            renewed: false,
            dressed: false,
            due: Vec::new(),
        };
        cave.loadout.players.insert(session, live);
    }
}

/// Each empty 0x3AA type of `equipped` (49 with the second slot) filled from the GeodeInventory:
/// the item of its type with the highest rarity, the first of equals.
fn fill_equipped(
    registry: &mut Registry,
    session: SessionId,
    suit: &Suit,
    content: &WorldContent,
) -> InventoryUpdate {
    let data = data();
    let ids = registry.entity_ids().clone();
    let mut update = InventoryUpdate::default();
    let Some(player) = registry.player_mut(session) else {
        return update;
    };
    for (&slot_type, &slot) in &data.equipped {
        let second = slot_type == data.reliquary2.slot_type;
        if second && suit.reliquary_slots < data.reliquary2.needs {
            continue;
        }
        let held = (player.inventory.container(ContainerKind::Modules)).map(|c| c.get(slot));
        if !matches!(held, Some(None)) {
            continue;
        }
        let wanted = if second { 48 } else { slot_type };
        let Some(bag) = player.inventory.container(ContainerKind::Geode) else {
            continue;
        };
        let mut best: Option<(usize, i64)> = None;
        for (at, held) in bag.slots().enumerate() {
            let Some(held) = held else { continue };
            let Some(def) = content.items.get(&held.item.prefab) else {
                continue;
            };
            let fits = def.equip.as_ref().is_some_and(|e| e.slot_type == wanted);
            if fits && best.is_none_or(|(_, rarity)| def.rarity > rarity) {
                best = Some((at, def.rarity));
            }
        }
        if let Some((at, _)) = best {
            let from = (ContainerKind::Geode, at);
            let to = (ContainerKind::Modules, slot);
            if let Ok(moved) = player.inventory.move_across(from, to, 1, &ids) {
                update.merge(moved);
            }
        }
    }
    update
}

/// `session`'s player joined its cave at `now` (the join hook, after the explorer's): its bound
/// modules' rows and omni values on, its G.A.S. full at a new maximum, its items as its entry shows
/// them ([`entry_modules`]). Its effects wait for the first tick after its load ([`tick`]).
pub fn bind(instance: &mut Instance, session: SessionId, now: Instant) -> Vec<Outgoing> {
    let _ = now;
    let Some(bound) = live(instance, session).map(|live| live.bound) else {
        return Vec::new();
    };
    let content = Arc::clone(instance.content());
    let Some(player) = instance.sim.players.get_mut(&session) else {
        return Vec::new();
    };
    if player.explorer.is_none() {
        return Vec::new();
    }
    let applied = applied(&player.inventory, &content, &bound);
    let change = player.stats.set(Source::Modules, applied.rows);
    let max = player.stats.max_health();
    let entity = player.entity;
    if !change.is_empty()
        && let Some(vitals) = instance.sim.ents.vitals.get_mut(&entity)
    {
        vitals.set_gas(max, max);
    }
    super::gather::set_mods(instance, session, applied.omni);
    if let Some(live) = instance
        .geode
        .as_mut()
        .and_then(|c| c.loadout.players.get_mut(&session))
    {
        live.shown = applied.shown;
    }
    Vec::new()
}

/// The bound 0x374 items of `session`'s player as its entry shows them over their prefabs (module
/// docs): each one's 0x82 f0 where its bound type is not its own and its 0x382 entries, keys 0, 1,
/// ... in node order; none outside a cave.
#[must_use]
pub fn entry_modules(instance: &Instance, session: SessionId) -> Vec<ModulePatch> {
    let (Some(live), Some(player)) = (live(instance, session), instance.sim.players.get(&session))
    else {
        return Vec::new();
    };
    patches(
        &player.inventory,
        instance.content(),
        &BTreeMap::new(),
        &live.shown,
    )
}

/// The loadout's clock at `now`: each player's items told after its load, its upgrades' effects
/// put on, then its rebinds due.
pub fn tick(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    let Some(cave) = instance.geode.as_mut() else {
        return Vec::new();
    };
    let present: Vec<SessionId> = instance.sim.players.keys().copied().collect();
    cave.loadout
        .players
        .retain(|session, _| present.contains(session));
    let sessions: Vec<SessionId> = cave.loadout.players.keys().copied().collect();
    let mut events = Vec::new();
    for session in sessions {
        let loaded = instance
            .sim
            .players
            .get(&session)
            .is_some_and(|p| !p.loading);
        let dressed = live(instance, session).is_some_and(|live| live.dressed);
        if loaded && !dressed {
            events.extend(rebind(
                instance,
                session,
                Vec::new(),
                InventoryUpdate::default(),
                now,
            ));
        }
        let Some(live) = instance
            .geode
            .as_mut()
            .and_then(|c| c.loadout.players.get_mut(&session))
        else {
            continue;
        };
        let (due, later): (Vec<_>, Vec<_>) = live.due.drain(..).partition(|(at, ..)| *at <= now);
        live.due = later;
        for (_, types, update) in due {
            events.extend(rebind(instance, session, types, update, now));
        }
    }
    events
}

/// `session`'s rebind at `now`: the list bound, the upgrades applied, the answer (module docs).
/// The first, after the load, tells the items alone.
fn rebind(
    instance: &mut Instance,
    session: SessionId,
    types: Vec<i64>,
    update: InventoryUpdate,
    now: Instant,
) -> Vec<Outgoing> {
    let content = Arc::clone(instance.content());
    let before = super::explorer::before_restat(instance, session);
    let Some(live) = live(instance, session).cloned() else {
        return Vec::new();
    };
    let Some(player) = instance.sim.players.get_mut(&session) else {
        return Vec::new();
    };
    if player.explorer.is_none() {
        return Vec::new();
    }
    let first = !live.dressed;
    let bound = list_bindings(&player.inventory, &content, &live.suit);
    let applied = applied(&player.inventory, &content, &bound);
    let modules = patches(&player.inventory, &content, &live.shown, &applied.shown);
    let modules_size =
        (player.inventory.container(ContainerKind::Discovery)).map_or(0, |c| c.len());
    let mut stats = player.stats.set(Source::Modules, applied.rows);
    // The companion's rows go in the same answer (G8b).
    stats.merge(super::companion::restat(player, &content));
    if !first {
        stats.merge(player.stats.renew(Source::Armor, !live.renewed));
    }
    // The list's types that changed or were asked; a companion's or reliquary's type re-sent
    // (OBSERVED 0x84 [46] = 2100 in each companion answer).
    let data = data();
    let listed = |t: i64| data.tools.contains(&t) || t == data.reliquary2.slot_type;
    let mut bindings: Vec<(usize, i64)> = Vec::new();
    for (at, (&was, &now)) in live.bound.iter().zip(&bound).enumerate() {
        let slot_type = 40 + at as i64;
        if listed(slot_type) && (was != now || types.contains(&slot_type)) {
            bindings.push((40 + at, now));
        }
    }
    for &slot_type in types.iter().filter(|&&t| !listed(t)) {
        if let (Some(&slot), Ok(at)) = (data.equipped.get(&slot_type), usize::try_from(slot_type)) {
            bindings.push((at, global_slot(ContainerKind::Modules, slot).unwrap_or(-1)));
        }
    }
    bindings.sort_unstable();
    let entity = player.entity;
    let (gone, came) = worn_change(&live.worn, &applied.effects);
    if let Some(live) = instance
        .geode
        .as_mut()
        .and_then(|c| c.loadout.players.get_mut(&session))
    {
        live.bound = bound;
        live.shown = applied.shown;
        live.worn = applied.effects;
        live.renewed |= !first;
        live.dressed = true;
    }
    super::gather::set_mods(instance, session, applied.omni);
    let mut events = Vec::new();
    let ended: Vec<EntityId> = (instance.sim.effects.on(entity))
        .filter(|effect| gone.contains(&effect.prefab))
        .map(|effect| effect.id)
        .collect();
    events.extend(instance.sim.end_effects(ended, true));
    events.extend(super::drain::put_on(instance, session, &came, now));
    // A companion swap's NPCs before the answer, its item's NPC after it (G8b).
    let (swap, named) = super::companion::rebound(instance, session, now);
    events.extend(swap);
    let told = !(update.is_empty() && modules.is_empty() && bindings.is_empty());
    if told || !stats.is_empty() {
        let answer = LoadoutEvent::Bound {
            player: entity,
            update,
            modules_size,
            modules,
            bindings,
            stats: stats.clone(),
        };
        events.push(Outgoing::new(session, WorldEvent::Loadout(answer)));
    }
    events.extend(named);
    if let Some(before) = before {
        events.extend(super::explorer::restated(
            instance, session, before, &stats, now,
        ));
    }
    events
}

/// The effects that go and those that come from `old` to `new`, a copy for a copy.
fn worn_change(old: &[String], new: &[String]) -> (Vec<String>, Vec<String>) {
    let mut gone = old.to_vec();
    let mut came = Vec::new();
    for path in new {
        match gone.iter().position(|held| held == path) {
            Some(at) => {
                gone.remove(at);
            }
            None => came.push(path.clone()),
        }
    }
    (gone, came)
}

/// Whether `session`'s player stands within `holder_r` of its cave's Pell.
fn near_pell(instance: &Instance, session: SessionId) -> bool {
    let (Some(cave), Some(player)) = (instance.geode.as_ref(), instance.sim.players.get(&session))
    else {
        return false;
    };
    let world = &super::GeodeData::builtin().world;
    let Some(row) = world.caves.get(&cave.letter) else {
        return false;
    };
    let pell = [world.pell.at[0], world.pell.settled_y, row.pell_z];
    let at = player.position.to_array();
    let d2: f32 = (0..3).map(|i| (at[i] - pell[i]).powi(2)).sum();
    d2 <= data().holder_r.powi(2)
}

/// `SelectModuleForSlot (global, asked)` of `session`'s player at `now` (module docs): what goes
/// out at once (a companion or reliquary moved outside a cave).
///
/// # Errors
///
/// [`Refusal::SlotFixed`] for a fixed type asked or held, [`Refusal::SlotLocked`] for 49 before
/// its slot, [`Refusal::NotModule`] for a type no choice takes or an item that does not fit it.
pub fn choose(
    registry: &mut Registry,
    store: &mut Store,
    session: SessionId,
    (global, asked): (i64, i64),
    now: Instant,
) -> Result<Vec<Outgoing>, Refusal> {
    let data = data();
    let player = registry.player(session).ok_or(Refusal::NotModule)?;
    let (account, entity) = (player.account, player.entity);
    let content = Arc::clone(registry.content());
    let held = player.inventory.at_global(global);
    let own = held.map(|slot| own_type(&content, &slot.item.prefab));
    let fits_tool = held.is_none() || is_tool(&player.inventory, &content, global);
    let asked = if own == Some(data.forced) {
        data.forced
    } else {
        asked
    };
    if data.fixed.contains(&asked) {
        return Err(Refusal::SlotFixed);
    }
    if !data.selectable.contains(&asked) {
        return Err(Refusal::NotModule);
    }
    let in_cave = live_mut(registry, session).map(|live| live.suit.clone());
    let mut suit = in_cave
        .clone()
        .unwrap_or_else(|| Suit::load(store, account));
    let at = resolve_global(global);
    let equipped_at = data
        .equipped
        .iter()
        .find(|(_, slot)| at == Some((ContainerKind::Modules, **slot)));
    // The type it is bound to (FACT `FUN_140670fa0`; OBSERVED vision, of type 43, chosen for 43
    // and bound): the list's, its 0x3AA slot's, its own when fixed; −1 for none.
    let current = suit
        .type_of(global)
        .or(equipped_at.map(|(slot_type, _)| *slot_type))
        .or(own.filter(|own| data.fixed.contains(own)))
        .unwrap_or(-1);
    if current == asked {
        return Ok(Vec::new());
    }
    if data.fixed.contains(&current) {
        return Err(Refusal::SlotFixed);
    }
    let second = data.reliquary2;
    if asked == second.slot_type && suit.reliquary_slots < second.needs {
        return Err(Refusal::SlotLocked);
    }
    let gated = registry.located(session).is_ok_and(|(_, instance)| {
        instance.geode.is_some() && instance.sim.world_type == super::WORLD_TYPE
    });
    let near = registry
        .located(session)
        .is_ok_and(|(_, instance)| near_pell(instance, session));
    let tool = data.tools.contains(&asked) || (asked == -1 && data.tools.contains(&current));
    if tool {
        if !fits_tool {
            return Err(Refusal::NotModule);
        }
        suit.choose_tool(asked, global);
        suit.save(store, account);
        if let Some(live) = live_mut(registry, session) {
            live.suit = suit;
            if near {
                let at = now + Duration::from_millis(data.answer_ms);
                live.due
                    .push((at, vec![asked, current], InventoryUpdate::default()));
            }
        }
        return Ok(Vec::new());
    }
    // A companion or reliquary: into its 0x3AA slot from the GeodeInventory.
    let wanted = if asked == second.slot_type { 48 } else { asked };
    let (Some(&slot), Some((ContainerKind::Geode, from))) = (data.equipped.get(&asked), at) else {
        return Err(Refusal::NotModule);
    };
    if own != Some(wanted) {
        return Err(Refusal::NotModule);
    }
    if gated && !near {
        return Ok(Vec::new());
    }
    let ids = registry.entity_ids().clone();
    let player = registry.player_mut(session).ok_or(Refusal::NotModule)?;
    let to = (ContainerKind::Modules, slot);
    let update = (player.inventory)
        .move_across((ContainerKind::Geode, from), to, 1, &ids)
        .map_err(|_| Refusal::NotModule)?;
    let quick = registry.quick_slots_of(session, &update);
    registry.note_inventory(account, &update, quick);
    if let Some(live) = live_mut(registry, session) {
        let at = now + Duration::from_millis(data.answer_ms);
        live.due.push((at, vec![asked], update));
        return Ok(Vec::new());
    }
    let others = match registry.located(session) {
        Ok((_, instance)) => instance.sessions().filter(|&to| to != session).collect(),
        Err(_) => Vec::new(),
    };
    Ok(inventory_events(session, entity, update, others))
}

/// `UnlockNextSlot (global)` on 0x35C of `session`'s player (module docs): the item taken, the
/// slots up by one, told at once; nothing at `needs` slots.
///
/// # Errors
///
/// [`Refusal::NotUnlocker`] for a slot that holds no item of the install's `unlockers`.
pub fn unlock_next_slot(
    registry: &mut Registry,
    store: &mut Store,
    session: SessionId,
    global: i64,
) -> Result<Vec<Outgoing>, Refusal> {
    let data = data();
    let player = registry.player(session).ok_or(Refusal::NotUnlocker)?;
    let (account, entity) = (player.account, player.entity);
    let content = Arc::clone(registry.content());
    let in_cave = live_mut(registry, session).map(|live| live.suit.clone());
    let mut suit = in_cave.unwrap_or_else(|| Suit::load(store, account));
    if suit.reliquary_slots >= data.reliquary2.needs {
        return Ok(Vec::new());
    }
    let player = registry.player_mut(session).ok_or(Refusal::NotUnlocker)?;
    let held = player.inventory.at_global(global);
    let unlocks = held.is_some_and(|slot| content.suit.unlockers.contains(&slot.item.prefab));
    let (Some((kind, at)), true) = (resolve_global(global), unlocks) else {
        return Err(Refusal::NotUnlocker);
    };
    let update = (player.inventory.take(kind, at, 1)).map_err(|_| Refusal::NotUnlocker)?;
    let quick = registry.quick_slots_of(session, &update);
    registry.note_inventory(account, &update, quick);
    suit.reliquary_slots += 1;
    suit.save(store, account);
    let slots = suit.reliquary_slots;
    if let Some(live) = live_mut(registry, session) {
        live.suit = suit;
    }
    let told = LoadoutEvent::Slots {
        player: entity,
        update,
        slots,
    };
    Ok(vec![Outgoing::new(session, WorldEvent::Loadout(told))])
}

/// `session`'s begin on `entity`: Pell's in a cave stands, his suit window the client's (`None`
/// for any other, no owner's).
pub fn interact(
    instance: &mut Instance,
    session: SessionId,
    entity: EntityId,
    seq: i64,
    now: Instant,
) -> Option<Vec<Outgoing>> {
    let _ = (session, seq, now);
    let pell = super::GeodeData::builtin().world.pell.id;
    (instance.geode.is_some() && entity.0 == pell).then(Vec::new)
}

/// The global slot bound to each of `session`'s ten slot types 40-49, of the list's types (42-44,
/// 49) alone: −1 for none or a player in no cave.
#[must_use]
pub fn bindings(instance: &Instance, session: SessionId) -> [i64; 10] {
    live(instance, session).map_or([-1; 10], |live| live.bound)
}

/// `session`'s reliquary slots (0x35C f5) in its cave; `None` outside one.
#[must_use]
pub fn reliquary_slots(instance: &Instance, session: SessionId) -> Option<i64> {
    live(instance, session).map(|live| live.suit.reliquary_slots)
}

/// The `upgradeTags` of `session`'s bound modules, for the tools that read them (G10a, G10b).
#[must_use]
pub fn tags(instance: &Instance, session: SessionId) -> Vec<String> {
    let (Some(live), Some(player)) = (live(instance, session), instance.sim.players.get(&session))
    else {
        return Vec::new();
    };
    let content = instance.content();
    let bound = all_bound(&player.inventory, content, &live.bound);
    let mut tags = Vec::new();
    for (_, global) in bound {
        let Some(slot) = player.inventory.at_global(global) else {
            continue;
        };
        for grant in grants_of(content, slot.item.data.upgrades()) {
            tags.extend(grant.tags.iter().cloned());
        }
    }
    tags
}

/// What `session`'s thrust spends a second over the boots' rate (module docs): 0 without boots,
/// else the product of their `thrustEnergyUsePerSecond_tier<n>` Multiplies for the tier it stands
/// in.
#[must_use]
pub fn thrust_factor(instance: &Instance, session: SessionId) -> f32 {
    let Some(player) = instance.sim.players.get(&session) else {
        return 0.0;
    };
    let content = instance.content();
    let held = modules(&player.inventory, content);
    let boots = held.into_iter().find(|(.., own)| *own == data().forced);
    let Some((_, global, ..)) = boots else {
        return 0.0;
    };
    let Some(slot) = player.inventory.at_global(global) else {
        return 0.0;
    };
    let tier = super::tiers::tier_at(instance, player.position.to_array()).unwrap_or(1);
    let name = format!("thrustEnergyUsePerSecond_tier{tier}");
    let grants = grants_of(content, slot.item.data.upgrades());
    let values = grants.iter().flat_map(|grant| &grant.values);
    let named = values.filter(|value| value.name == name && value.op == 4);
    // The companions' module modifiers on the boots too (G10a).
    let held = super::tools::held_modifiers(instance, session, &slot.item.prefab);
    let held = held
        .into_iter()
        .filter(|value| value.name == name && value.op == 4);
    let held: f32 = held.map(|value| value.amount).product();
    named.map(|value| value.amount).product::<f32>() * held
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The install's upgrades and Space Expanders (`TRV_INSTALL`; skipped when unset): a `stats`
    /// node, a `compound` flattened, an `effects` node, the unlockers list.
    #[test]
    fn the_suit_content_reads_from_the_install() {
        let Ok(path) = std::env::var("TRV_INSTALL") else {
            eprintln!("skipped: TRV_INSTALL unset");
            return;
        };
        let install = libretrv_content::Install::open(&path).unwrap();
        let suit = read_suit(&install);
        let ncharge = &suit.grants["ncharge_02"].stats;
        let rows: Vec<(i64, i64, f32, &str, i64)> = (ncharge.iter())
            .map(|m| (m.stat, m.op, m.amount, m.label.as_str(), m.flags))
            .collect();
        assert_eq!(rows, [(42, 1, 10.0, "nchargeupgrademods", 20)]);
        let boots = &suit.grants["jump_thruster_04"];
        let tier = UpgradeValue {
            name: "thrustEnergyUsePerSecond_tier1".into(),
            op: 4,
            amount: 0.5,
        };
        assert_eq!(
            (boots.values.as_slice(), boots.effects.len()),
            (&[tier][..], 1)
        );
        assert_eq!(suit.grants["jump_thruster_06"].effects.len(), 1);
        assert!(
            suit.unlockers
                .iter()
                .any(|item| item == "item/unlocker/geode_slot_unlocker")
        );
    }
}

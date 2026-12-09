//! The vault tier (D6a; plan D6a "Vault", rewards.md §3, gap-2-8 §6, §8).
//!
//! - At a vault tier's boss death (`boss_died`, from [`super::chests::boss_died`]) the Shadowy
//!   Soul Vault stands on D3b's first ring about the chest, the storage chest and the shadowkey
//!   station on its second, turned 180° (OBSERVED gap-2-6 §4.3), each unless the lair stood one
//!   already. The vault is a lock of the players present ([`crate::locks`]), told in the same frame;
//!   each of them takes its vault index of the week, the count of distinct indices its week holds
//!   ([`week_index`]; the store's at its join, `joined`, then this world's), and the records'
//!   [`super::records::vault_entry`] runs (D6c).
//! - A member's Delve Shadowkey ([`crate::Registry::use_key`]) takes the key and shows it through at
//!   the answer; its pay (`crate::Registry::delve_vault_opened`) waits for its frame, +2.08-2.11 s
//!   from the use (OBSERVED), then every drop falls at once with the key loot, theirs, which goes
//!   34-40 ms later, and [`super::records::vault_opened`] runs (D6c). A member below the zone's
//!   power rank uses no key on it, so keeps the key (ours); one below it by its pay gets nothing
//!   and `$Requirement_LootLevelDetailed` says why.
//! - The pay (`vault_items`): the week index's row of the install's floor sets f1 (FACT; none
//!   past its last), 5 pieces (the key loot's 0x4E f7) of the vault's rarity row, a Crystal piece
//!   by its rows (the player's Light its band, its karma its pity; INFERRED), Shadow Caches,
//!   Astral Echoes, gearcrafting boxes and warpseeds (ours on OBSERVED, loot.yaml `vault`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_store::{AccountId, Store, WorldId};
use serde::Deserialize;
use tracing::warn;

use super::DelveData;
use super::chests::{self, LootStep, run_draw, unit};
use super::devices::{DelveDevice, DeviceKind, DeviceState};
use super::events::{CommonPart, Part};
use super::later::What;
use super::plan::TierPlan;
use super::store::{DelveRecord, VaultEntry, VaultWeek};
use super::types::SpawnRecord;
use crate::DelveKind;
use crate::content::WorldContent;
use crate::drops::{self, LookFrom};
use crate::events::{EntityId, Outgoing, SessionId};
use crate::gear::{Dice, Wearer};
use crate::instance::Instance;
use crate::locks::{Lock, VaultKit};
use crate::loot::ItemStack;
use crate::loot_tags::{Drawn, Found, RollAt, Source};
use crate::{Registry, worlds::ZoneLevel};

/// The Shadowy Soul Vault's state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ShadowChestState {
    /// Its 0x02 f22, its prefab's health.
    pub health: f64,
    /// Each member's vault index of the week, taken at the boss's death.
    pub indexes: BTreeMap<AccountId, i64>,
}

/// The personal chest's state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PersonalChestState {}

/// A storage chest's state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StorageChestState {}

/// The shadow key station's state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ShadowkeyState {}

/// loot.yaml `vault`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct VaultData {
    pub key_loot: String,
    pub reach: f32,
    pub answer_ms: u64,
    pub payout_ms: [u64; 2],
    pub key_loot_yaw: f32,
    pub despawn_ms: [u64; 2],
    pub yaw: f32,
    pub warpseed: u32,
    pub shadow_cache: ShadowCache,
    pub astral: Astral,
    pub gearcrafting: Gearcrafting,
    pub ring: Ring,
}

/// loot.yaml `vault.shadow_cache`: round(`per_zone` · zone − `less`) from zone `from`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct ShadowCache {
    pub item: String,
    pub from: u8,
    pub per_zone: f64,
    pub less: f64,
}

/// loot.yaml `vault.astral`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Astral {
    pub item: String,
    pub chance: f32,
    pub count: [u32; 2],
    pub found: Found,
}

/// loot.yaml `vault.gearcrafting`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Gearcrafting {
    pub item: String,
    pub from: u8,
    pub count: [u32; 2],
}

/// loot.yaml `vault.ring`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Ring {
    pub first: [f32; 2],
    pub second: [f32; 2],
    pub step: f32,
    pub apart: f32,
}

/// loot.yaml `crystal`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct CrystalData {
    pub bands: [f32; 2],
    pub rows: Vec<CrystalRow>,
}

/// A Crystal rarity's row: its chance by band, its least zone level and its pity.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct CrystalRow {
    pub chance: [f64; 3],
    pub from: u8,
    pub pity: u32,
}

/// A vault's pay waiting for its frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Due {
    /// When it falls.
    pub(crate) at: Instant,
    /// Its player.
    pub(crate) session: SessionId,
    /// Its player's entity, the key loot's owner.
    pub(crate) owner: EntityId,
    /// The vault's tier.
    pub(crate) tier: u32,
    /// Where the vault stands.
    pub(crate) spot: [f32; 3],
    /// What falls.
    pub(crate) drawn: Drawn,
}

/// The loot data's vault part, built in.
fn data() -> &'static VaultData {
    &DelveData::builtin().loot.vault
}

/// The vault index the next vault of `week` takes at Unix ms `now`: how many distinct indices the
/// week holds (gap-2-8 §6.3, ours), 0 once it ended.
#[must_use]
pub fn week_index(week: &VaultWeek, now: i64) -> i64 {
    let indices: BTreeSet<i64> = week.entries(now).iter().map(|entry| entry.index).collect();
    i64::try_from(indices.len()).unwrap_or(i64::MAX)
}

/// `session`'s player joined the delve world of `instance`: its account's vault week as the store
/// keeps it, unless the world holds it already. Nothing outside a delve.
pub(crate) fn joined(instance: &mut Instance, store: &mut Store, session: SessionId) {
    let Some(account) = instance
        .sim
        .players
        .get(&session)
        .map(|player| player.account)
    else {
        return;
    };
    let Some(delve) = instance.delve.as_mut() else {
        return;
    };
    if delve.loot.weeks.contains_key(&account) {
        return;
    }
    let week = DelveRecord::load(store, account).map_or_else(
        |error| {
            warn!(account = %account, %error, "a delve record did not read: its vault week starts empty");
            VaultWeek::default()
        },
        |record| record.vault,
    );
    delve.loot.weeks.insert(account, week);
}

/// The vault tier `plan`'s devices at its boss's death at `now`, about the chest at `chest_at`
/// (module docs).
pub(crate) fn boss_died(
    instance: &mut Instance,
    plan: &TierPlan,
    chest_at: [f32; 3],
    now: Instant,
) -> Vec<Outgoing> {
    let vault = data();
    let n = plan.n;
    let has = |instance: &Instance, kind: DeviceKind| {
        (instance.devices()).any(|(_, device)| device.tier == n && device.kind == kind)
    };
    let mut events = Vec::new();
    if !has(instance, DeviceKind::ShadowChest) {
        events.extend(spawn_vault(instance, plan, chest_at, now));
    }
    for (kind, salt) in [
        (DeviceKind::PersonalChest, 2),
        (DeviceKind::ShadowkeyStation, 3),
    ] {
        let Some(prefab) = kind.prefab().filter(|_| !has(instance, kind)) else {
            continue;
        };
        let at = ring_spot(instance, n, chest_at, vault.ring.second, salt);
        let id = instance.sim.ids.next();
        let device = DelveDevice::new(kind, prefab, n).facing(vault.yaw);
        instance.spawn_device(id, device, at, None);
        let record = SpawnRecord {
            yaw: Some(vault.yaw),
            ..SpawnRecord::bare(Some(kind), prefab, n, at)
        };
        events.extend(instance.show_created(id, record));
    }
    events.extend(super::records::vault_entry(instance, n, now));
    events
}

/// `plan`'s tier's vault at its first ring spot about `chest_at`, locked for the players present
/// at the zone's power rank, each with its week's index (module docs).
fn spawn_vault(
    instance: &mut Instance,
    plan: &TierPlan,
    chest_at: [f32; 3],
    now: Instant,
) -> Vec<Outgoing> {
    let (vault, n) = (data(), plan.n);
    let kind = DeviceKind::ShadowChest;
    let prefab = kind.prefab().unwrap_or_default();
    let content = Arc::clone(instance.content());
    let health = f64::from(crate::content::whole_hits(content.prefabs.get(prefab)).max(1));
    let at = ring_spot(instance, n, chest_at, vault.ring.first, 1);
    let accounts: Vec<AccountId> = instance.sim.players.values().map(|p| p.account).collect();
    let Some(delve) = instance.delve.as_mut() else {
        return Vec::new();
    };
    let now_ms = super::path::unix_ms(delve, now);
    let ends = crate::tower::week_end(now_ms);
    // 0x272 f2 f1, KDelveCreationType (INFERRED gap-2-8 §6.3).
    let mode = match delve.order().mode {
        DelveKind::Public => 0,
        DelveKind::Private => 1,
        DelveKind::Challenge => 2,
    };
    let mut indexes = BTreeMap::new();
    for account in accounts {
        let week = delve.loot.weeks.entry(account).or_default();
        let index = week_index(week, now_ms);
        let entry = VaultEntry {
            index,
            kind: mode,
            at_ms: now_ms,
            opened: false,
        };
        week.push(entry, now_ms, ends);
        indexes.insert(account, index);
    }
    let mut device = DelveDevice::new(kind, prefab, n);
    device.state = DeviceState::ShadowChest(ShadowChestState { health, indexes });
    let id = instance.sim.ids.next();
    instance.spawn_device(id, device, at, None);
    let kit = VaultKit {
        lock: Lock {
            loot: vault.key_loot.clone(),
            ..Lock::default()
        },
        floor: 0,
        difficulty: crate::tower::Difficulty::Normal,
        souls: Vec::new(),
        souls_per_week: 0,
        reach: vault.reach,
        answer: Duration::from_millis(vault.answer_ms),
    };
    instance.lock_delve_vault(id, kit, (prefab, chests::loot_rank(plan.level)));
    // Its 0x172 is born with it, as the column view sends it later (`chests::view_parts`).
    let mut parts = vec![Part::Common(CommonPart::Health(health))];
    parts.extend(
        instance
            .lock_of(id)
            .map(|lock| Part::Loot(chests::LootPart::Lock(lock))),
    );
    let record = SpawnRecord {
        parts,
        ..SpawnRecord::bare(Some(kind), prefab, n, at)
    };
    instance.show_created(id, record)
}

/// A spot on the ring `[start, end]` about `centre` in tier `n` (D3b's rule, loot.yaml `ring`): a
/// uniform angle drawn of the run and `salt`; the radius from `start` up by the ring's step until
/// the rounded offset is at least `start` out and every device of the tier stands the ring's
/// `apart` away, or `end`.
fn ring_spot(
    instance: &Instance,
    n: u32,
    centre: [f32; 3],
    [start, end]: [f32; 2],
    salt: u64,
) -> [f32; 3] {
    let ring = &data().ring;
    let theta = unit(run_draw(instance, &[u64::from(n), 0xD6A2, salt])) * std::f64::consts::TAU;
    let (sin, cos) = (theta as f32).sin_cos();
    let standing: Vec<[f32; 3]> = (instance.devices())
        .filter(|(_, device)| device.tier == n)
        .filter_map(|(id, _)| instance.sim.ents.place.get(&id).map(|place| place.at))
        .collect();
    let mut radius = start;
    loop {
        let (dx, dz) = ((radius * cos).round(), (radius * sin).round());
        let at = [centre[0] + dx, centre[1], centre[2] + dz];
        let apart = |other: &[f32; 3]| (other[0] - at[0]).hypot(other[2] - at[2]) >= ring.apart;
        let fits = dx.hypot(dz) >= start && standing.iter().all(apart);
        if fits || radius >= end {
            return at;
        }
        radius += ring.step.max(0.1);
    }
}

/// What a vault's pay is drawn from (`vault_items`).
#[derive(Clone, Copy)]
pub(crate) struct VaultRoll<'a> {
    /// The member's vault index of the week.
    pub(crate) index: i64,
    /// The tier's zone level.
    pub(crate) zone: u8,
    /// The key loot's gear count, 0x4E f7.
    pub(crate) pieces: u32,
    /// The member's Light (stat 39), its Crystal band.
    pub(crate) light: f32,
    /// The member's wear, none for an unknown class.
    pub(crate) wearer: Option<&'a Wearer>,
    /// The member's Magic Find.
    pub(crate) magic_find: f32,
}

/// What `roll` pays, drawn from `seed` with the member's Crystal `karma` (module docs): the fixed
/// part, the pieces (each Magic Find raised in `raised`), the Crystal piece, then the rest; with how
/// many items lead that the Daily Bonus leaves (the fixed part and the gear).
pub(crate) fn vault_items(
    content: &WorldContent,
    roll: &VaultRoll<'_>,
    karma: &mut [u32; 5],
    seed: u64,
) -> (Drawn, usize) {
    let vault = data();
    let fixed = usize::try_from(roll.index).ok();
    let fixed = fixed.and_then(|index| content.floor_sets.vaults.get(index));
    let mut items: Vec<ItemStack> = (fixed.into_iter().flatten())
        .filter_map(|(item, count)| Some(ItemStack::new(item, u32::try_from(*count).ok()?)))
        .filter(|stack| stack.count > 0)
        .collect();
    let lead = items.len();
    let rows = &DelveData::builtin().loot.chests.rarity.vault;
    let made = roll.wearer.map(|wearer| {
        let wear = (wearer, roll.magic_find);
        chests::pieces(content, rows, roll.zone, wear, roll.pieces, seed)
    });
    let made = made.unwrap_or_default();
    let raised =
        (made.iter().enumerate()).filter_map(|(at, (_, raised))| raised.then_some(lead + at));
    let raised = raised.collect();
    items.extend(made.into_iter().map(|(piece, _)| piece));
    let crystal = roll.wearer.and_then(|wearer| {
        crystal(
            content,
            (roll.zone, roll.light),
            wearer,
            karma,
            seed.rotate_left(19),
        )
    });
    items.extend(crystal);
    let gear = items.len();
    let mut dice = Dice(seed.rotate_left(43));
    let mut found = Vec::new();
    let zone = f64::from(roll.zone);
    let cache = &vault.shadow_cache;
    let caches = (cache.per_zone * zone - cache.less).round().max(0.0) as u32;
    let mut stacks = Vec::new();
    if roll.zone >= cache.from {
        stacks.push((cache.item.clone(), caches));
    }
    let between = |dice: &mut Dice, [low, high]: [u32; 2]| {
        low + u32::try_from(dice.below(i64::from(high.saturating_sub(low)) + 1)).unwrap_or(0)
    };
    let astral = &vault.astral;
    if dice.unit() * 100.0 < astral.chance {
        stacks.push((astral.item.clone(), between(&mut dice, astral.count)));
        found.push(astral.found.clone());
    }
    let crafting = &vault.gearcrafting;
    if roll.zone >= crafting.from {
        stacks.push((crafting.item.clone(), between(&mut dice, crafting.count)));
    }
    let warpseed = &DelveData::builtin().loot.chests.warpseed.item;
    stacks.push((warpseed.clone(), vault.warpseed));
    let stacks = stacks.into_iter().filter(|(_, count)| *count > 0);
    items.extend(stacks.map(|(item, count)| ItemStack::new(item, count)));
    let drawn = Drawn {
        items,
        found,
        raised,
        ..Drawn::default()
    };
    (drawn, gear)
}

/// The Crystal piece a member at zone level `zone` with `light` gets, drawn from `seed` with its
/// `karma` (module docs): the rows from Crystal5 down, each at its band's chance where the zone
/// holds it, a hit at once when its karma reached its pity; a miss adds to its karma, a hit clears
/// it and gives a piece of a slot `wearer` wears, evenly.
pub(crate) fn crystal(
    content: &WorldContent,
    (zone, light): (u8, f32),
    wearer: &Wearer,
    karma: &mut [u32; 5],
    seed: u64,
) -> Option<ItemStack> {
    let rules = &DelveData::builtin().loot.crystal;
    let band = rules.bands.iter().filter(|&&from| light >= from).count();
    let mut dice = Dice(seed);
    let rows = rules.rows.iter().enumerate().rev();
    let hit = rows
        .filter(|(_, row)| zone >= row.from)
        .find_map(|(at, row)| {
            let held = karma.get_mut(at)?;
            let chance = row.chance.get(band).copied().unwrap_or(0.0);
            if *held >= row.pity || f64::from(dice.unit()) < chance {
                *held = 0;
                Some(at)
            } else {
                *held = held.saturating_add(1);
                None
            }
        })?;
    let rarity = libretrv_content::tables::item_rarity::CRYSTAL1 + i64::try_from(hit).ok()?;
    let gear = &content.data.loot().gear;
    let worn = drops::wears(wearer);
    let pieces: Vec<_> = (gear.crystal.pieces(rarity))
        .filter_map(|path| content.items.get(&path))
        .filter(|def| worn(def))
        .collect();
    let def = pieces.get(usize::try_from(dice.below(i64::try_from(pieces.len()).ok()?)).ok()?)?;
    let stars = gear.stars.draw(&mut dice)?.0;
    let from = LookFrom::Fell {
        drawn: rarity,
        biome: None,
    };
    drops::piece(content, def, (rarity, stars), from, seed.rotate_left(7))
}

/// The key loot of `due` at its vault, its player's, in the asset form (OBSERVED: yaw 90°, 0x0C
/// {f0 = f1 = the player}, 0xD4 [dark tag, `taggedaffixes`, `Delve Objective`, `tier2`]), gone
/// 34-40 ms later.
fn key_loot(instance: &mut Instance, due: &Due, now: Instant) -> Vec<Outgoing> {
    let vault = data();
    let plan = &DelveData::builtin().plan;
    let level = (instance.delve())
        .and_then(|delve| delve.plans.made(due.tier))
        .map_or(0, |made| made.level);
    let (_, dark) = super::births::dark(plan, level, &[]);
    let tier = format!("{}{}", plan.tags.tier, plan.vault.tier_tag);
    let tags = vec![
        dark,
        plan.tags.affixes.clone(),
        plan.tags.objective.clone(),
        tier,
    ];
    let kind = DeviceKind::KeyLoot;
    let id = instance.sim.ids.next();
    let device =
        DelveDevice::new(kind, vault.key_loot.clone(), due.tier).facing(vault.key_loot_yaw);
    instance.spawn_device(id, device, due.spot, None);
    let team = CommonPart::Team {
        owner: Some(due.owner),
        team: Some(due.owner.0.cast_signed()),
        spawner: None,
        quest: None,
    };
    let record = SpawnRecord {
        yaw: Some(vault.key_loot_yaw),
        parts: vec![Part::Common(team), Part::Common(CommonPart::Tags(tags))],
        ..SpawnRecord::bare(Some(kind), vault.key_loot.clone(), due.tier, due.spot)
    };
    let events = instance.show_created(id, record);
    let draw = run_draw(instance, &[id.0, 0xD6A4]);
    let gone = now + super::path::delay(draw, vault.despawn_ms);
    if let Some(delve) = instance.delve.as_mut() {
        delve
            .later_mut()
            .push(gone, What::Loot(LootStep::Despawn(id)));
    }
    events
}

impl Registry {
    /// The member `owner` of `session` is through the delve vault `vault` of `world` at `now`
    /// (`Registry::open_vaults`; module docs): its pay drawn with one roll of the registry's dice,
    /// waiting for its frame; or, below the zone's power rank, its refusal.
    pub(crate) fn delve_vault_opened(
        &mut self,
        world: WorldId,
        session: SessionId,
        (vault, owner): (EntityId, EntityId),
        now: Instant,
    ) -> Vec<Outgoing> {
        let seed = self.loot_seed();
        let content = Arc::clone(self.content());
        let wearer = self.wearer(session).ok();
        let (days, patron) = self.loot_days(session, now);
        let Some(player) = self.player(session) else {
            return Vec::new();
        };
        let stats = &player.stats;
        let account = player.account;
        let power = stats.power_rank();
        let light = stats.value(crate::combat::LIGHT);
        let magic_find = stats.value(drops::MAGIC_FIND_STAT);
        let Some(instance) = self.instance_mut(world) else {
            return Vec::new();
        };
        let Some(device) = instance.sim.ents.device.get(&vault).cloned() else {
            return Vec::new();
        };
        let DeviceState::ShadowChest(state) = &device.state else {
            return Vec::new();
        };
        let Some(spot) = instance.sim.ents.place.get(&vault).map(|place| place.at) else {
            return Vec::new();
        };
        let n = device.tier;
        let Some(delve) = instance.delve.as_mut() else {
            return Vec::new();
        };
        let level = delve.plans.made(n).map_or(0, |plan| plan.level);
        let rank = chests::loot_rank(level);
        if power < rank {
            return vec![chests::below_rank(session, rank)];
        }
        let now_ms = super::path::unix_ms(delve, now);
        let week = delve.loot.weeks.get(&account);
        let index = (state.indexes.get(&account).copied())
            .unwrap_or_else(|| week.map_or(0, |week| week_index(week, now_ms)));
        let key = content
            .prefabs
            .get(&data().key_loot)
            .and_then(|prefab| prefab.loot);
        let zone = ZoneLevel::clamped(i64::from(level)).get();
        let roll = VaultRoll {
            index,
            zone,
            pieces: key.map_or(5, |loot| loot.count.max(0.0) as u32),
            light,
            wearer: wearer.as_ref(),
            magic_find,
        };
        let karma = delve.loot.karma.entry(account).or_default();
        let (mut drawn, gear) = vault_items(&content, &roll, karma, seed);
        let at = RollAt {
            days,
            patron,
            source: Some(Source::Vault),
            ..RollAt::new(0, zone)
        };
        at.boost(&content, &mut drawn.items[gear..], seed.rotate_left(37));
        let draw = run_draw(instance, &[vault.0, session.0, 0xD6A3]);
        let due = Due {
            at: now + super::path::delay(draw, data().payout_ms),
            session,
            owner,
            tier: n,
            spot,
            drawn,
        };
        if let Some(delve) = instance.delve.as_mut() {
            delve.loot.due.push(due);
        }
        Vec::new()
    }

    /// The delve vaults' pays due in `world` at `now`: each one's drops for its player, the key
    /// loot, then the records' [`super::records::vault_opened`]. Nothing outside a delve.
    pub(crate) fn delve_loot_due(&mut self, world: WorldId, now: Instant) -> Vec<Outgoing> {
        let Some(delve) = self
            .instance_mut(world)
            .and_then(|instance| instance.delve.as_mut())
        else {
            return Vec::new();
        };
        if delve.loot.due.iter().all(|due| due.at > now) {
            return Vec::new();
        }
        let (due, wait) = std::mem::take(&mut delve.loot.due)
            .into_iter()
            .partition(|due| due.at <= now);
        delve.loot.due = wait;
        let mut events = Vec::new();
        for due in due {
            let drawn = due.drawn.clone();
            let paid = self.drop_drawn(world, due.session, due.spot, drawn, now, "a delve vault's");
            events.extend(paid);
            if let Some(instance) = self.instance_mut(world) {
                events.extend(key_loot(instance, &due, now));
                events.extend(super::records::vault_opened(instance, due.session, now));
            }
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::time::{Duration, Instant};

    use libretrv_content::tables::{ItemDef, LootSpec, Prefab, item_rarity, item_type};

    use super::super::chests::testing::{
        ALICE, BOB, CAROL, entity, given, installed, item, put, tier, world,
    };
    use super::*;
    use crate::delves::events::DelveEvent;
    use crate::delves::hooks;
    use crate::events::WorldEvent;
    use crate::instance::MobDeath;
    use crate::inventory::ItemData;

    const KEY: &str = "item/key/delvekey_01";

    /// The install's fixed part, rows 0-2 of the floor sets' f1 (rewards.md §3: titansoul 17/18/19,
    /// moonsoul 3, divinesoul 0/1/1, the t2 private stepper 1, delve_freerange 5, mana_expansion
    /// 1), none past the last row; then 5 pieces, a Crystal piece at most, and zone 12's rest.
    fn install_rows(content: &WorldContent) {
        let key = content.prefabs.get(&data().key_loot).and_then(|p| p.loot);
        assert_eq!(key.map(|loot| loot.count), Some(5.0));
        let shadow = content.prefabs.get("gameplay/chest_delve_shadow").unwrap();
        assert!(
            shadow.keys.iter().any(|key| key == KEY),
            "{:?}",
            shadow.keys
        );
        let wearer = Wearer::of_types(&[item_type::WEAPON_MELEE]);
        for (index, titansoul, divinesoul) in [(0, 17, 0), (1, 18, 1), (2, 19, 1), (99, 0, 0)] {
            let roll = VaultRoll {
                index,
                zone: 12,
                pieces: 5,
                light: 0.0,
                wearer: Some(&wearer),
                magic_find: 0.0,
            };
            let (drawn, gear) = vault_items(content, &roll, &mut [0; 5], 7);
            let count = |item: &str| {
                let stacks = drawn.items.iter().filter(|stack| stack.prefab == item);
                stacks.map(|stack| stack.count).sum::<u32>()
            };
            let fixed = u32::from(index < 3);
            assert_eq!(
                [
                    "item/crafting/titansoul",
                    "item/crafting/moonsoul",
                    "item/crafting/divinesoul",
                    "placeable/matchmaker/t2/private",
                    "item/lootbox/delve_freerange",
                    "item/unlocker/mysticism/mana_expansion",
                ]
                .map(count),
                [titansoul, 3 * fixed, divinesoul, fixed, 5 * fixed, fixed],
                "row {index}"
            );
            let pieces = (drawn.items.iter()).filter(|s| matches!(s.data, ItemData::Gear(_)));
            assert!((5..=6).contains(&pieces.count()), "row {index}: {drawn:?}");
            assert!(gear <= drawn.items.len());
            assert_eq!(count(&data().shadow_cache.item), 13);
            assert_eq!(count(&data().gearcrafting.item), 2);
            assert_eq!(count("item/crafting/warpseed"), 7);
        }
    }

    /// Plan D6a test 2, the vault and the path drops:
    /// - a vault week's index counts its distinct indices and is 0 again at `tower::week_end`;
    /// - a vault tier's boss death stands the heavy chest, the vault on the first ring locked for
    ///   the three present (each at index 0 of its week), the storage chest and shadowkey station
    ///   on the second turned 180°;
    /// - alice's Delve Shadowkey goes through at the answer, 220 ms; her pay falls 2.08-2.11 s
    ///   from the use (7 warpseeds at zone 1), with her key loot, gone 34-40 ms later; bob's and
    ///   carol's nothing;
    /// - the install's fixed rows 0-2 ([`install_rows`], with `TRV_INSTALL`);
    /// - `delveLootCommon`'s geode share of 2,000 seeded path kills at zones 1, 7, 12 and 13 (11,
    ///   32, 43, 44 %) within 3.5 points;
    /// - a boss's trophy at 5 % of 2,000 deaths within 1.6 points, a `noloot` path mob's none.
    #[test]
    fn the_vault_opens_by_key_and_the_path_drops_hold_their_rates() {
        // The week.
        let start = 1_765_000_000_000;
        let ends = crate::tower::week_end(start);
        let mut week = VaultWeek::default();
        assert_eq!(week_index(&week, start), 0);
        for (index, at) in [(0, start), (1, start + 1), (1, start + 2)] {
            let entry = VaultEntry {
                index,
                kind: 1,
                at_ms: at,
                opened: false,
            };
            week.push(entry, at, ends);
        }
        assert_eq!(
            (week_index(&week, ends - 1), week_index(&week, ends)),
            (2, 0)
        );

        if let Some(content) = installed() {
            install_rows(&content);
        }

        // The vault tier.
        let vault = data();
        let warpseed = "item/crafting/warpseed";
        let trophy = "placeable/deco/trophy_crab_blue";
        let key = ItemDef {
            category: "Items".into(),
            channel: Some(2.0),
            ..ItemDef::new(KEY)
        };
        let items = vec![key, item(warpseed), item(&vault.astral.item), item(trophy)];
        let shadow = Prefab {
            path: "gameplay/chest_delve_shadow".into(),
            keys: vec![KEY.into()],
            ..Prefab::default()
        };
        let key_loot = Prefab {
            path: vault.key_loot.clone(),
            loot: Some(LootSpec {
                count: 5.0,
                floor: item_rarity::EPIC,
                reach: 0.0,
            }),
            ..Prefab::default()
        };
        let (mut store, mut registry, world) = world(items, vec![shadow, key_loot]);
        let mut now = Instant::now();
        let p = [1_714.0, 32.0, 80.0];
        tier(&mut registry, world, 2, (25, 1, true), p);
        let chest_at = [p[0] + 0.5, p[1], p[2] + 0.5];
        for session in [ALICE, BOB, CAROL] {
            put(&mut registry, world, session, p);
        }
        let instance = registry.instance_mut(world).unwrap();
        let _ = hooks::on_boss_death(instance, 2, EntityId(999), now);
        let devices: BTreeMap<_, _> = (instance.devices())
            .map(|(id, device)| {
                (
                    device.kind,
                    (id, device.clone(), instance.sim.ents.place[&id].at),
                )
            })
            .collect();
        let off = |at: [f32; 3]| (at[0] - chest_at[0]).hypot(at[2] - chest_at[2]);
        let heavy = &devices[&DeviceKind::Chest { heavy: true }];
        assert_eq!(heavy.1.prefab, "gameplay/chest_delve_lootlevel_01");
        let (shadow, ref device, at) = devices[&DeviceKind::ShadowChest];
        assert!((8.0..=10.3).contains(&off(at)), "{at:?}");
        let DeviceState::ShadowChest(state) = &device.state else {
            panic!("{device:?}");
        };
        let ids = [ALICE, BOB, CAROL].map(|session| registry.player(session).unwrap().account);
        assert_eq!(state.indexes, ids.map(|id| (id, 0)).into_iter().collect());
        for kind in [DeviceKind::PersonalChest, DeviceKind::ShadowkeyStation] {
            let (_, device, at) = &devices[&kind];
            assert!((12.5..=15.7).contains(&off(*at)), "{kind:?} {at:?}");
            assert_eq!(device.yaw, Some(180.0));
        }
        let members = [ALICE, BOB, CAROL].map(|session| entity(&registry, session));
        let view = chests::view_parts(registry.instance(world).unwrap(), shadow);
        let lock = (view.into_iter()).find_map(|part| match part {
            Part::Loot(chests::LootPart::Lock(lock)) => Some(lock),
            _ => None,
        });
        let lock = lock.unwrap();
        assert_eq!(
            (&lock.keys[..], &lock.loot),
            (&[KEY.to_owned()][..], &vault.key_loot)
        );
        assert_eq!(lock.reserved, members);

        // Alice's key.
        let account = registry.player(ALICE).unwrap().account;
        let stack = [ItemStack::new(KEY, 1)];
        registry
            .grant_items(&mut store, account, &stack, &[])
            .unwrap();
        let held = registry.inventory(ALICE).unwrap().items();
        let held = held.filter(|(_, _, slot)| slot.item.prefab == KEY);
        let key = held.map(|(_, _, slot)| slot.item.id).next().unwrap();
        assert!(registry.use_key(ALICE, key, 1, now));
        let used = now;
        let (mut through, mut fell, mut spawned, mut gone) = (None, None, None, None);
        let mut paid = BTreeMap::new();
        while now < used + Duration::from_millis(2_400) {
            now += Duration::from_millis(10);
            let told = registry.tick(now);
            for outgoing in &told {
                match &outgoing.event {
                    WorldEvent::LockChanged { vault, lock }
                        if *vault == shadow && lock.opened.contains(&members[0]) =>
                    {
                        through.get_or_insert(now - used);
                    }
                    WorldEvent::Delve(DelveEvent::Spawn { entity, record, .. })
                        if record.prefab == vault.key_loot =>
                    {
                        spawned.get_or_insert((*entity, now - used, record.clone()));
                    }
                    WorldEvent::PropRemoved { entity, .. }
                        if spawned.as_ref().is_some_and(|(loot, ..)| loot == entity) =>
                    {
                        gone.get_or_insert(now - used);
                    }
                    _ => {}
                }
            }
            let falling = given(&told);
            if !falling.is_empty() {
                fell.get_or_insert(now - used);
                paid.extend(falling);
            }
        }
        let ms = |at: Option<Duration>| at.map(|at| at.as_millis());
        assert_eq!(ms(through), Some(220));
        let fell = ms(fell).unwrap();
        assert!((2_080..=2_110).contains(&fell), "{fell}");
        let (_, at, record) = spawned.unwrap();
        assert_eq!(at.as_millis(), fell);
        assert!((34..=50).contains(&(ms(gone).unwrap() - fell)), "{gone:?}");
        assert_eq!(record.yaw, Some(vault.key_loot_yaw));
        let tags = record.parts.iter().find_map(|part| match part {
            Part::Common(CommonPart::Tags(tags)) => Some(tags.clone()),
            _ => None,
        });
        let tags = tags.unwrap();
        assert_eq!(tags[1..], ["taggedaffixes", "Delve Objective", "tier2"]);
        assert!(
            paid.keys().all(|(owner, _)| *owner == members[0]),
            "{paid:?}"
        );
        assert_eq!(paid.get(&(members[0], warpseed.to_owned())), Some(&7));
        assert_eq!(registry.inventory(ALICE).unwrap().count_of(KEY), 0);

        // At a zone-13 vault (power rank 15,000) her next key is refused and kept.
        let p = [3_378.0, 32.0, 80.0];
        tier(&mut registry, world, 4, (31, 13, true), p);
        put(&mut registry, world, ALICE, p);
        let instance = registry.instance_mut(world).unwrap();
        let _ = hooks::on_boss_death(instance, 4, EntityId(997), now);
        registry
            .grant_items(&mut store, account, &stack, &[])
            .unwrap();
        let held = registry.inventory(ALICE).unwrap().items();
        let held = held.filter(|(_, _, slot)| slot.item.prefab == KEY);
        let key = held.map(|(_, _, slot)| slot.item.id).next().unwrap();
        assert!(!registry.use_key(ALICE, key, 2, now));
        assert_eq!(registry.inventory(ALICE).unwrap().count_of(KEY), 1);

        // The path drops.
        let content = Arc::clone(registry.content());
        let common = ["delveLootCommon".to_owned()];
        for (zone, share) in [(1, 0.11), (7, 0.32), (12, 0.43), (13, 0.44)] {
            let hits = (0..2_000_u64).filter(|&seed| {
                let at = RollAt::new(0, zone);
                let drawn =
                    (content.loot_tags).roll(&common, at, crate::worldgen::mix(seed), &content);
                (drawn.items.iter()).any(|stack| stack.prefab == "item/currency/delve_basic")
            });
            let got = hits.count() as f64 / 2_000.0;
            assert!((got - share).abs() < 0.035, "zone {zone}: {got}");
        }
        for session in [BOB, CAROL] {
            put(&mut registry, world, session, [p[0] + 500.0, p[1], p[2]]);
        }
        let plan = &DelveData::builtin().plan;
        let death = |mob: u64, tags: Vec<String>| MobDeath {
            mob: EntityId(10_000 + mob),
            prefab: "npc/crab_blue".into(),
            tags,
            at: p,
            killer: Some(ALICE),
            boss: None,
            pinata: false,
        };
        let boss = vec![
            format!("{}Standard", plan.tags.lair_boss),
            "crabbluetrophy".into(),
        ];
        let deaths: Vec<_> = (0..2_000).map(|mob| death(mob, boss.clone())).collect();
        let told = registry.delve_kill_drops(world, &deaths, now);
        let trophies = given(&told).get(&(members[0], trophy.to_owned())).copied();
        let rate = f64::from(trophies.unwrap_or(0)) / 2_000.0;
        assert!((rate - 0.05).abs() < 0.016, "{rate}");
        let quiet = vec![plan.tags.no_loot.clone(), "crabbluetrophy".into()];
        let deaths: Vec<_> = (0..2_000).map(|mob| death(mob, quiet.clone())).collect();
        assert_eq!(
            given(&registry.delve_kill_drops(world, &deaths, now)),
            BTreeMap::new()
        );
    }
}

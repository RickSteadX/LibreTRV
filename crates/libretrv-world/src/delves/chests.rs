//! Delve chests and path drops (D6a; plan D6a, rewards.md §1-§2, gap-2-8 §2-§5, §7, §9).
//!
//! - The boss's death ([`boss_died`], `hooks::on_boss_death`) stands the tier's chest at C = P +
//!   (0.5, 0, 0.5): the standard one, the heavy one on a vault tier, its prefab by the depth's band
//!   (loot.yaml `chests.bands`, ours), in the asset form with 0xD4 f1 [`Delve Objective`, `tierN`]
//!   and 0x02 f22 its health, its prefab's (3 or 5, a point a hit; OBSERVED). In a world of the t2
//!   stepper's tag a Personalized Chest stands beside it at loot.yaml's chance, its owner the placer
//!   first and then a random player, shown to its owner alone ([`hidden_from`]). A vault tier adds
//!   its vault ([`super::vault`]). A chest of the tier that already stands (D3b's) is kept.
//! - A broken chest pays (`crate::Registry::pay_delve_chests`) each player within its 0x4E f19,
//!   the breaker first, at most `chests.sharing` (ours), a personal chest its owner alone: below
//!   the zone's power rank nothing and `$Requirement_LootLevelDetailed` (INFERRED); else its own
//!   `chest_items`: 0x4E f7 pieces of a hat, a face or its class's weapon, each drawn from the
//!   source's rarity row of the zone level and then raised by its Magic Find; max(5, floor(d/10))
//!   Inert Geodes (×3 heavy), floor(d/10) Delver's Caches (heavy), a warpseed (INFERRED, OBSERVED);
//!   then, for a player present more than half the boss fight ([`super::presence::share`]), the
//!   chance rolls (trophy case, banner part, the boss's banner recipe; ours), else
//!   `$Delve_Loot_WasntPresentForMajorityOfBossBattle` once.
//! - A path kill (`crate::Registry::delve_kill_drops`): its geode is loot_tags.yaml's
//!   `delveLootCommon`, its gear piece the mobs' own 0x4E f7 × `gear.mob_scale`; here its trophy, its
//!   prefab's `<mob>trophy` tag at loot.yaml's rate (a boss's at its own, its `noloot` aside), and the
//!   XP Coin behind its switch.

use std::sync::Arc;
use std::time::Instant;

use serde::Deserialize;

use super::DelveData;
use super::devices::{DelveDevice, DeviceKind, DeviceState};
use super::events::{CommonPart, DelveEvent, Part};
use super::plan::{self, TierPlan};
use super::types::SpawnRecord;
use crate::Registry;
use crate::content::WorldContent;
use crate::data::{DropRarity, Weights};
use crate::drops::{self, LookFrom};
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::gear::{Dice, Wearer};
use crate::instance::{Broken, Instance, MobDeath};
use crate::locks::Lock;
use crate::loot::ItemStack;
use crate::loot_tags::{Drawn, RollAt, Source};
use crate::worlds::ZoneLevel;
use libretrv_store::WorldId;

/// The chests' and drops' components on the wire.
#[derive(Debug, Clone, PartialEq)]
pub enum LootPart {
    /// The vault's 0x172 whole, its keys among it: the column view's sends of it.
    Lock(Lock),
}

/// A lair chest's state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChestState {
    /// A Personalized Chest's owner, who alone sees it and is paid.
    pub owner: Option<SessionId>,
    /// Its tier's depth.
    pub depth: u32,
    /// Its tier's zone level.
    pub level: u32,
    /// Its tier's boss prefab, whose banner recipe it may give.
    pub boss: String,
    /// Its 0xD4 f1.
    pub tags: Vec<String>,
}

/// The vault key drop's state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KeyLootState {}

/// What a delve world keeps of its loot.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LootState {
    /// The vaults' payouts waiting for their frame ([`super::vault`]).
    pub(crate) due: Vec<super::vault::Due>,
    /// Whether a Personalized Chest was given yet: the first is the placer's.
    pub(crate) personal_given: bool,
    /// Each account's vault week: the store's at its join, then this world's entries.
    pub(crate) weeks:
        std::collections::BTreeMap<libretrv_store::AccountId, super::store::VaultWeek>,
    /// Each account's Crystal karma, Crystal1 to Crystal5 ([`super::vault`]; ours: the world's).
    pub(crate) karma: std::collections::BTreeMap<libretrv_store::AccountId, [u32; 5]>,
}

/// A chest's source, whose rules it pays by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChestSource {
    /// `chest_delve_standard_0N`.
    Standard,
    /// `chest_delve_lootlevel_0N`.
    Heavy,
    /// `chest_delve_personal`.
    Personal,
}

/// data/delves/loot.yaml. Its file holds each value's source.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct LootData {
    pub src: String,
    pub chests: ChestsData,
    pub personal: PersonalData,
    pub vault: super::vault::VaultData,
    pub crystal: super::vault::CrystalData,
    pub trophies: TrophyData,
    pub xp_coin: XpCoin,
}

/// loot.yaml `chests`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct ChestsData {
    pub standard: String,
    pub heavy: String,
    pub personal: String,
    pub bands: [u32; 2],
    pub hits: BySource<f64>,
    pub reach: BySource<f32>,
    pub offset: [f32; 3],
    pub sharing: usize,
    pub rarity: Rarities,
    pub geodes: Geodes,
    pub caches: PerDepth,
    pub warpseed: Counted,
    pub trophy_case: ByChest,
    pub banner: ByChestPrefix,
    pub boss_banner: BossBanner,
    pub presence: Presence,
}

impl LootData {
    /// The prefabs the loot reads (`content::world_prefabs`' roots): each band's chests, the
    /// personal one, the vault and its key loot, whose 0x4E, health and keys it takes.
    #[must_use]
    pub fn prefabs(&self) -> Vec<String> {
        let chests = &self.chests;
        let stems = [&chests.standard, &chests.heavy];
        let banded =
            (1..=chests.bands.len() + 1).flat_map(|band| stems.map(|stem| format!("{stem}{band}")));
        let vault = DeviceKind::ShadowChest.prefab().map(str::to_owned);
        let own = [chests.personal.clone(), self.vault.key_loot.clone()];
        banded.chain(own).chain(vault).collect()
    }
}

impl ChestsData {
    /// The prefab of a chest `heavy` or not at `depth`: its band's suffix (ours).
    #[must_use]
    pub fn prefab(&self, heavy: bool, depth: u32) -> String {
        let band = 1 + self.bands.iter().filter(|&&from| depth >= from).count();
        let stem = if heavy { &self.heavy } else { &self.standard };
        format!("{stem}{band}")
    }
}

/// A value per chest source.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct BySource<T> {
    pub standard: T,
    pub heavy: T,
    pub personal: T,
}

impl<T: Copy> BySource<T> {
    /// `source`'s.
    pub fn of(&self, source: ChestSource) -> T {
        match source {
            ChestSource::Standard => self.standard,
            ChestSource::Heavy => self.heavy,
            ChestSource::Personal => self.personal,
        }
    }
}

/// loot.yaml `chests.rarity`: each source's rows.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Rarities {
    pub standard: Vec<RarityRow>,
    pub heavy: Vec<RarityRow>,
    pub vault: Vec<RarityRow>,
}

/// A rarity row: up to zone level `to`, its draw.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct RarityRow {
    pub to: u8,
    pub rarity: Weights<DropRarity>,
}

/// loot.yaml `chests.geodes`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Geodes {
    pub item: String,
    pub least: u32,
    pub per: u32,
    pub heavy: u32,
}

/// An item, one per `per` depth.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct PerDepth {
    pub item: String,
    pub per: u32,
}

/// An item and its count.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Counted {
    pub item: String,
    pub count: u32,
}

/// An item at a percent per chest, standard (and personal) and heavy.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct ByChest {
    pub item: String,
    pub standard: f32,
    pub heavy: f32,
}

/// One of the items under `prefix`, evenly, at a percent per chest.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct ByChestPrefix {
    pub prefix: String,
    pub standard: f32,
    pub heavy: f32,
}

/// The boss's banner recipe, `prefix` + its prefab's tail, at a percent.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct BossBanner {
    pub prefix: String,
    pub chance: f32,
}

/// loot.yaml `chests.presence`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Presence {
    pub least: f64,
    pub absent: String,
}

/// loot.yaml `personal`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct PersonalData {
    pub tag: String,
    pub chance: f32,
    pub offset: [f32; 3],
}

/// loot.yaml `trophies`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct TrophyData {
    pub path: f32,
    pub boss: f32,
    pub prefix: String,
    pub map: std::collections::BTreeMap<String, String>,
}

/// loot.yaml `xp_coin`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct XpCoin {
    pub on: bool,
    pub from_depth: u32,
    pub chance: f32,
    pub item: String,
}

/// The loot data, built in.
fn data() -> &'static LootData {
    &DelveData::builtin().loot
}

/// A unit in 0..1 of `draw`.
pub(crate) fn unit(draw: u64) -> f64 {
    (draw >> 11) as f64 / (1_u64 << 53) as f64
}

/// The run's own draw of `parts` ([`super::path::draw`]); 0 outside a delve.
pub(crate) fn run_draw(instance: &Instance, parts: &[u64]) -> u64 {
    let seed = instance.delve().map_or(0, |delve| delve.plans.run().seed);
    super::path::draw(seed, parts)
}

/// `at` moved by `offset`.
pub(crate) fn offset(at: [f32; 3], by: [f32; 3]) -> [f32; 3] {
    [at[0] + by[0], at[1] + by[1], at[2] + by[2]]
}

/// A tier's chest tags, 0xD4 f1: [`Delve Objective`, `tier<grade>`] (OBSERVED gap-1-2 §5).
fn tier_tags(plan: &TierPlan) -> Vec<String> {
    let data = &DelveData::builtin().plan;
    let grade = if plan.vault {
        data.vault.tier_tag
    } else {
        data.vault.plain_tag
    };
    vec![
        data.tags.objective.clone(),
        format!("{}{grade}", data.tags.tier),
    ]
}

/// Tier `n`'s boss died at `now` (module docs; `hooks::on_boss_death`): its chest, a Personalized
/// Chest at its chance, and on a vault tier the vault's devices.
pub fn boss_died(instance: &mut Instance, n: u32, now: Instant) -> Vec<Outgoing> {
    let Some(plan) = plan::plan_of(instance, n) else {
        return Vec::new();
    };
    let lair = instance.delve().and_then(|delve| delve.path.tiers.get(&n));
    let Some(lair) = lair.map(|tier| tier.lair) else {
        return Vec::new();
    };
    let chest_at = offset(lair, data().chests.offset);
    let standing = instance
        .devices()
        .any(|(_, device)| device.tier == n && matches!(device.kind, DeviceKind::Chest { .. }));
    let mut events = Vec::new();
    if !standing {
        events.extend(spawn_chest(instance, &plan, chest_at, None));
    }
    events.extend(personal_chest(instance, &plan, chest_at));
    if plan.vault {
        events.extend(super::vault::boss_died(instance, &plan, chest_at, now));
    }
    events
}

/// The chest of `plan`'s tier at `at`, a Personalized Chest of `owner`'s, made and shown.
pub(crate) fn spawn_chest(
    instance: &mut Instance,
    plan: &TierPlan,
    at: [f32; 3],
    owner: Option<SessionId>,
) -> Vec<Outgoing> {
    let chests = &data().chests;
    let source = match owner {
        Some(_) => ChestSource::Personal,
        None if plan.vault => ChestSource::Heavy,
        None => ChestSource::Standard,
    };
    let heavy = source == ChestSource::Heavy;
    let prefab = match source {
        ChestSource::Personal => chests.personal.clone(),
        _ => chests.prefab(heavy, plan.depth),
    };
    let content = Arc::clone(instance.content());
    let hits = crate::content::whole_hits(content.prefabs.get(&prefab));
    let hits = if hits == 0 {
        chests.hits.of(source)
    } else {
        f64::from(hits)
    };
    let per_hit = f64::from(content.data.chest_per_hit());
    let tags = tier_tags(plan);
    let kind = DeviceKind::Chest { heavy };
    let mut device = DelveDevice::new(kind, prefab.clone(), plan.n);
    device.state = DeviceState::Chest(ChestState {
        owner,
        depth: plan.depth,
        level: plan.level,
        boss: plan.boss_prefab.clone(),
        tags: tags.clone(),
    });
    let id = instance.sim.ids.next();
    instance.spawn_device(id, device, at, Some((hits, per_hit)));
    let record = SpawnRecord {
        parts: vec![
            Part::Common(CommonPart::Tags(tags)),
            Part::Common(CommonPart::Health(hits)),
        ],
        ..SpawnRecord::bare(Some(kind), prefab, plan.n, at)
    };
    instance.show_created(id, record)
}

/// A Personalized Chest beside the chest at `at` (module docs), at loot.yaml's chance in a world
/// of its tag.
fn personal_chest(instance: &mut Instance, plan: &TierPlan, at: [f32; 3]) -> Vec<Outgoing> {
    let personal = &data().personal;
    let Some(delve) = instance.delve() else {
        return Vec::new();
    };
    let tagged = (delve.order().forced.iter()).any(|entry| entry.name == personal.tag);
    let draw = run_draw(instance, &[u64::from(plan.n), 0xD6A1]);
    if !tagged || unit(draw) * 100.0 >= f64::from(personal.chance) {
        return Vec::new();
    }
    let creator = delve.order().creator;
    let first = !delve.loot.personal_given;
    let players = &instance.sim.players;
    let placer = (players.iter())
        .find(|(_, player)| first && Some(player.account) == creator)
        .map(|(&session, _)| session);
    let sessions: Vec<SessionId> = players.keys().copied().collect();
    let random = || {
        let at = usize::try_from(draw >> 32).unwrap_or(0) % sessions.len().max(1);
        sessions.get(at).copied()
    };
    let Some(owner) = placer.or_else(random) else {
        return Vec::new();
    };
    if let Some(delve) = instance.delve.as_mut() {
        delve.loot.personal_given = true;
    }
    spawn_chest(instance, plan, offset(at, personal.offset), Some(owner))
}

/// Whether `device` is kept from `session`'s view: another player's Personalized Chest.
#[must_use]
pub fn hidden_from(device: &DelveDevice, session: SessionId) -> bool {
    match &device.state {
        DeviceState::Chest(chest) => chest.owner.is_some_and(|owner| owner != session),
        _ => false,
    }
}

/// The parts the column view's send of the device `entity` carries: a chest's tags and health
/// left, the vault's health and lock (`hooks::view_parts`).
pub fn view_parts(instance: &Instance, entity: EntityId) -> Vec<Part> {
    let Some(device) = instance.sim.ents.device.get(&entity) else {
        return Vec::new();
    };
    match &device.state {
        DeviceState::Chest(chest) => {
            let left = instance.sim.ents.vitals.get(&entity);
            let left = left.map_or(0.0, |vitals| vitals.now());
            vec![
                Part::Common(CommonPart::Tags(chest.tags.clone())),
                Part::Common(CommonPart::Health(left)),
            ]
        }
        DeviceState::ShadowChest(vault) => {
            let mut parts = vec![Part::Common(CommonPart::Health(vault.health))];
            if let Some(lock) = instance.lock_of(entity) {
                parts.push(Part::Loot(LootPart::Lock(lock)));
            }
            parts
        }
        _ => Vec::new(),
    }
}

/// What one looter's chest roll is drawn from (`chest_items`).
#[derive(Debug, Clone, Copy)]
pub struct ChestRoll<'a> {
    /// The chest's source.
    pub source: ChestSource,
    /// Its tier's depth.
    pub depth: u32,
    /// Its tier's zone level.
    pub zone: u8,
    /// Its gear count, 0x4E f7.
    pub pieces: u32,
    /// Whether the looter was present enough to keep the chance rolls.
    pub present: bool,
    /// Its tier's boss prefab.
    pub boss: &'a str,
}

/// What `roll` gives a looter who wears by `wearer` (none for one whose class is unknown) with
/// `magic_find`, drawn from `seed` (module docs): its pieces first, each Magic Find raised in
/// `raised`, and how many they are.
pub(crate) fn chest_items(
    content: &WorldContent,
    roll: &ChestRoll<'_>,
    (wearer, magic_find): (Option<&Wearer>, f32),
    seed: u64,
) -> (Drawn, usize) {
    let chests = &data().chests;
    let rows = match roll.source {
        ChestSource::Heavy => &chests.rarity.heavy,
        _ => &chests.rarity.standard,
    };
    let pieces = wearer.map(|wearer| {
        pieces(
            content,
            rows,
            roll.zone,
            (wearer, magic_find),
            roll.pieces,
            seed,
        )
    });
    let (mut items, raised): (Vec<ItemStack>, Vec<bool>) =
        pieces.unwrap_or_default().into_iter().unzip();
    let gear = items.len();
    let heavy = roll.source == ChestSource::Heavy;
    let tenth = |per: u32| roll.depth / per.max(1);
    let geodes = tenth(chests.geodes.per).max(chests.geodes.least);
    let geodes = if heavy {
        geodes * chests.geodes.heavy
    } else {
        geodes
    };
    let mut stacks = vec![(chests.geodes.item.as_str(), geodes)];
    if heavy {
        stacks.push((chests.caches.item.as_str(), tenth(chests.caches.per)));
    }
    stacks.push((chests.warpseed.item.as_str(), chests.warpseed.count));
    let mut dice = Dice(seed.rotate_left(23));
    if roll.present {
        let at = |standard: f32, heavy_rate: f32| if heavy { heavy_rate } else { standard };
        let case = &chests.trophy_case;
        if dice.unit() * 100.0 < at(case.standard, case.heavy) {
            stacks.push((case.item.as_str(), 1));
        }
        let banner = &chests.banner;
        let part = (dice.unit() * 100.0 < at(banner.standard, banner.heavy))
            .then(|| one_under(content, &banner.prefix, &mut dice))
            .flatten();
        let tail = roll.boss.rsplit('/').next().unwrap_or(roll.boss);
        let recipe = format!("{}{tail}", chests.boss_banner.prefix);
        let recipe = (dice.unit() * 100.0 < chests.boss_banner.chance)
            .then_some(recipe)
            .filter(|recipe| content.items.get(recipe).is_some());
        items.extend(
            part.into_iter()
                .chain(recipe)
                .map(|item| ItemStack::new(item, 1)),
        );
    }
    let made = stacks.into_iter().filter(|&(_, count)| count > 0);
    items.extend(made.map(|(item, count)| ItemStack::new(item, count)));
    let raised = (raised.iter().enumerate())
        .filter_map(|(at, &raised)| raised.then_some(at))
        .collect();
    let drawn = Drawn {
        items,
        raised,
        ..Drawn::default()
    };
    (drawn, gear)
}

/// One of the install's items under `prefix`, evenly; `None` for none.
fn one_under(content: &WorldContent, prefix: &str, dice: &mut Dice) -> Option<String> {
    let under: Vec<&str> = (content.items.under(prefix))
        .map(|def| def.path.as_str())
        .collect();
    if under.is_empty() {
        return None;
    }
    let at = usize::try_from(dice.below(i64::try_from(under.len()).ok()?)).ok()?;
    under.get(at).map(|&path| path.to_owned())
}

/// `count` loot pieces for `wearer` with `magic_find` at zone level `zone`, each drawn from the
/// first of `rows` that holds there (the last past them all), then raised by Magic Find up to the
/// zone row's `most` (`crate::drops`), with whether it was; fewer where the install has none it
/// wears.
pub(crate) fn pieces(
    content: &WorldContent,
    rows: &[RarityRow],
    zone: u8,
    (wearer, magic_find): (&Wearer, f32),
    count: u32,
    seed: u64,
) -> Vec<(ItemStack, bool)> {
    let rules = &content.data.loot().gear;
    let chance = content.data.tuning().loot.magic_find.chance(magic_find);
    let row = rows.iter().find(|row| row.to >= zone).or(rows.last());
    let Some(row) = row else {
        return Vec::new();
    };
    let made = (0..count).filter_map(|turn| {
        let seed = crate::worldgen::mix(seed.wrapping_add(u64::from(turn) + 1));
        let mut dice = Dice(seed);
        let drawn = match row.rarity.draw(&mut dice)? {
            DropRarity::Is(rarity) => rarity,
            DropRarity::Shadow => match rules.shadow.draw(&mut dice)? {
                DropRarity::Is(rarity) => rarity,
                DropRarity::Shadow => return None,
            },
        };
        let rarity = drops::magic_find(drawn, chance, rules.most_at(zone), &mut dice);
        let stars = rules.stars.draw(&mut dice)?.0;
        let def = content.pick_piece_of(drops::wears(wearer), seed.rotate_left(29))?;
        let from = LookFrom::Fell { drawn, biome: None };
        let piece = drops::piece(content, def, (rarity, stars), from, seed.rotate_left(17))?;
        Some((piece, rarity > drawn))
    });
    made.collect()
}

/// The power rank zone level `level` asks of a looter (FACT the table `FUN_140953a10`;
/// INFERRED the gate, gap-2-8 §9).
#[must_use]
pub fn loot_rank(level: u32) -> i64 {
    ZoneLevel::clamped(i64::from(level)).power_rank()
}

/// `$Requirement_LootLevelDetailed` to `session`, {0} `rank`.
pub(crate) fn below_rank(session: SessionId, rank: i64) -> Outgoing {
    let key = super::Refusal::LootLevel
        .key()
        .unwrap_or_default()
        .to_owned();
    let line = DelveEvent::Loc {
        key,
        f0: SYSTEM_LINE,
        args: vec![rank.to_string()],
    };
    Outgoing::new(session, WorldEvent::Delve(line))
}

/// The LOC's field 3 of a system line (OBSERVED −65536).
const SYSTEM_LINE: i32 = -65_536;

/// `entity`'s share of tier `n`'s record at `now` ([`super::presence::share`]): 0 for a player
/// the record lacks, 1 without a record (ours).
pub(crate) fn presence(instance: &Instance, n: u32, entity: EntityId, now: Instant) -> f64 {
    let Some(delve) = instance.delve() else {
        return 1.0;
    };
    let now_ms = super::path::unix_ms(delve, now);
    let state = delve.service().state();
    let Some(record) = (state.tiers.iter()).find(|record| record.tier == i64::from(n)) else {
        return 1.0;
    };
    (record.player(entity)).map_or(0.0, |pd| super::presence::share(record, pd, now_ms))
}

/// The trophy `tag` gives (module docs): the map's, else the install's `prefix` item whose tail,
/// lower case and without underscores, is the tag's stem; `None` for no trophy tag or none such.
pub(crate) fn trophy_of(content: &WorldContent, tag: &str) -> Option<String> {
    let trophies = &data().trophies;
    if let Some(item) = trophies.map.get(tag) {
        return Some(item.clone());
    }
    let lower = tag.to_ascii_lowercase();
    let stem = lower.strip_suffix("trophy")?.trim_end_matches('_');
    let squash = |text: &str| text.replace('_', "");
    let stem = squash(stem);
    (!stem.is_empty()).then_some(())?;
    let found = content.items.under(&trophies.prefix).find(|def| {
        let tail = &def.path[trophies.prefix.len()..];
        squash(&tail.to_ascii_lowercase()) == stem
    });
    found.map(|def| def.path.clone())
}

/// What a delayed loot step does (`hooks::step`).
#[derive(Debug, Clone, PartialEq)]
pub enum LootStep {
    /// The vault's key loot goes ([`super::vault`]).
    Despawn(EntityId),
}

/// One delayed loot step at `now`.
pub(crate) fn step(instance: &mut Instance, step: LootStep, now: Instant) -> Vec<Outgoing> {
    let _ = now;
    match step {
        LootStep::Despawn(id) => instance.remove_device(id),
    }
}

impl Registry {
    /// The delve chests among the broken `chests` of `world` pay at `now` (module docs), each with
    /// one roll of the registry's dice.
    pub(crate) fn pay_delve_chests(
        &mut self,
        world: WorldId,
        chests: Vec<Broken>,
        now: Instant,
    ) -> Vec<Outgoing> {
        let mut events = Vec::new();
        for chest in chests {
            events.extend(self.pay_delve_chest(world, &chest, now));
        }
        events
    }

    /// One broken delve chest's pay (module docs).
    fn pay_delve_chest(&mut self, world: WorldId, chest: &Broken, now: Instant) -> Vec<Outgoing> {
        let seed = self.loot_seed();
        let content = Arc::clone(self.content());
        let rules = &data().chests;
        let Some(instance) = self.instance_mut(world) else {
            return Vec::new();
        };
        let Some(device) = instance.sim.ents.device.get(&chest.entity).cloned() else {
            return Vec::new();
        };
        let DeviceState::Chest(state) = device.state.clone() else {
            return Vec::new();
        };
        let source = match (device.kind, state.owner) {
            (_, Some(_)) => ChestSource::Personal,
            (DeviceKind::Chest { heavy: true }, None) => ChestSource::Heavy,
            _ => ChestSource::Standard,
        };
        let loot = content
            .prefabs
            .get(&device.prefab)
            .and_then(|prefab| prefab.loot);
        let count = loot.map_or(0, |loot| loot.count.max(0.0) as u32);
        let reach = loot.map_or(rules.reach.of(source), |loot| loot.reach);
        let looters = match state.owner {
            Some(owner) => (instance.sim.players.contains_key(&owner))
                .then_some(owner)
                .into_iter()
                .collect(),
            None => instance.chest_looters(chest.by, chest.at, (reach, rules.sharing)),
        };
        let zone = u8::try_from(state.level.min(u32::from(ZoneLevel::MAX.get()))).unwrap_or(0);
        let rank = loot_rank(state.level);
        let looters: Vec<_> = (looters.into_iter())
            .filter_map(|session| {
                let player = instance.sim.players.get(&session)?;
                let share = presence(instance, device.tier, player.entity, now);
                Some((
                    session,
                    share > rules.presence.least,
                    player.stats.power_rank(),
                ))
            })
            .collect();
        let mut events = Vec::new();
        for (turn, (looter, present, power)) in (1..).zip(looters) {
            if power < rank {
                events.push(below_rank(looter, rank));
                continue;
            }
            if !present {
                let absent = DelveEvent::Info {
                    key: rules.presence.absent.clone(),
                    args: Vec::new(),
                };
                events.push(Outgoing::new(looter, WorldEvent::Delve(absent)));
            }
            let seed = crate::worldgen::mix(seed ^ turn);
            let wearer = self.wearer(looter).ok();
            let magic_find = (self.player(looter))
                .map_or(0.0, |player| player.stats.value(drops::MAGIC_FIND_STAT));
            let roll = ChestRoll {
                source,
                depth: state.depth,
                zone,
                pieces: count,
                present,
                boss: &state.boss,
            };
            let made = chest_items(&content, &roll, (wearer.as_ref(), magic_find), seed);
            let (mut drawn, gear) = made;
            let (days, patron) = self.loot_days(looter, now);
            let at = RollAt {
                days,
                patron,
                source: Some(Source::Chest),
                ..RollAt::new(0, zone)
            };
            // The Daily Bonus on the rest (Delve Day's geodes, data/loot.yaml).
            at.boost(&content, &mut drawn.items[gear..], seed.rotate_left(37));
            events.extend(self.drop_drawn(world, looter, chest.at, drawn, now, "a delve chest's"));
        }
        events
    }

    /// The trophies and XP Coins of the mobs of `deaths` that died in the delve `world` at `now`
    /// (module docs), one roll of the registry's dice in all; nothing outside a delve.
    pub(crate) fn delve_kill_drops(
        &mut self,
        world: WorldId,
        deaths: &[MobDeath],
        now: Instant,
    ) -> Vec<Outgoing> {
        if deaths.is_empty() {
            return Vec::new();
        }
        let seed = self.loot_seed();
        let content = Arc::clone(self.content());
        let loot = data();
        let plan = &DelveData::builtin().plan;
        let near = content.data.loot().near;
        let Some(instance) = self
            .instance(world)
            .filter(|instance| instance.delve.is_some())
        else {
            return Vec::new();
        };
        let mut drops = Vec::new();
        for death in deaths {
            let has = |name: &str| death.tags.iter().any(|tag| tag.eq_ignore_ascii_case(name));
            let boss = (death.tags.iter()).any(|tag| tag.starts_with(&plan.tags.lair_boss));
            if !boss && has(&plan.tags.no_loot) {
                continue;
            }
            let rate = if boss {
                loot.trophies.boss
            } else {
                loot.trophies.path
            };
            let tags = death.tags.iter();
            let trophy = tags
                .filter(|tag| boss || content.loot_tags.rolls(tag).is_empty())
                .find_map(|tag| trophy_of(&content, tag));
            let depth = instance.delve().map_or(0, |delve| {
                let n = super::types::region_of(death.at[0]);
                delve.plans.made(n).map_or(0, |plan| plan.depth)
            });
            let coin = loot.xp_coin.on && !boss && depth >= loot.xp_coin.from_depth;
            let reach = (content.prefabs.get(&death.prefab))
                .and_then(|prefab| prefab.loot)
                .map_or(near.reach, |spec| spec.reach);
            let killer = death
                .killer
                .filter(|k| instance.sim.players.contains_key(k));
            let sharers = (instance.sim).looters(killer, death.at, (reach, near.most), |_| true);
            for sharer in sharers {
                let mut dice = Dice(crate::worldgen::mix(seed ^ death.mob.0 ^ (sharer.0 << 32)));
                if let Some(trophy) = trophy.as_ref().filter(|_| dice.unit() * 100.0 < rate) {
                    drops.push((sharer, death.at, ItemStack::new(trophy.clone(), 1)));
                }
                if coin && dice.unit() * 100.0 < loot.xp_coin.chance {
                    drops.push((
                        sharer,
                        death.at,
                        ItemStack::new(loot.xp_coin.item.clone(), 1),
                    ));
                }
            }
        }
        let mut events = Vec::new();
        for (sharer, at, item) in drops {
            let drawn = Drawn {
                items: vec![item],
                ..Drawn::default()
            };
            events.extend(self.drop_drawn(world, sharer, at, drawn, now, "a delve kill's"));
        }
        events
    }
}

/// What D6a's tests share: a delve world of the loot's items, its tiers set by hand.
#[cfg(test)]
pub(crate) mod testing {
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use libretrv_content::tables::{ItemCatalog, ItemDef, Prefab, Prefabs};
    use libretrv_store::{Store, WorldId, WorldKind};

    use super::super::path::TierPath;
    use super::super::{DelveData, DelveOrder, plan};
    use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
    use crate::test_rig::{account, class, flat_hub, palette, registry};
    use crate::{
        BlockCatalog, ClassCatalog, PlayerSeed, Position, Registry, WorldContent, WorldFactory,
        WorldSpec,
    };

    pub(crate) const ALICE: SessionId = SessionId(1);
    pub(crate) const BOB: SessionId = SessionId(2);
    pub(crate) const CAROL: SessionId = SessionId(3);

    /// A stackable item of `path`.
    pub(crate) fn item(path: &str) -> ItemDef {
        ItemDef {
            category: "Items".into(),
            stackable: true,
            ..ItemDef::new(path)
        }
    }

    /// A depth-23 private delve on flat ground with `items` and `prefabs`, alice (its creator), bob
    /// and carol in it at power rank 1,000.
    pub(crate) fn world(items: Vec<ItemDef>, prefabs: Vec<Prefab>) -> (Store, Registry, WorldId) {
        let mut store = Store::open_in_memory().unwrap();
        let blocks = BlockCatalog::from_palette(&palette()).unwrap();
        let classes = ClassCatalog::from_classes(&[class("knight")]).unwrap();
        let content = WorldContent::new(blocks, classes)
            .with_items(ItemCatalog::from_items(items))
            .with_prefabs(Prefabs::from_prefabs(prefabs));
        let content = Arc::new(content);
        let flat = flat_hub(&content.blocks);
        let factory = move |spec: &WorldSpec<'_>| {
            flat.setup(&WorldSpec {
                kind: WorldKind::Hub,
                ..*spec
            })
        };
        let mut registry = registry(content, factory);
        let members: Vec<_> = (1..=3).map(|n| account(&mut store, n)).collect();
        let mut order = DelveOrder::private(&DelveData::builtin().world, 23, members.clone());
        order.forced.clear();
        let world = (registry.open_delve(&mut store, &order, 7, (0.0, 1_000))).unwrap();
        for (n, member) in members.into_iter().enumerate() {
            let session = SessionId(n as u64 + 1);
            let mut seed = PlayerSeed::new(member);
            seed.base_stats[crate::stats::POWER_RANK] = 1_000.0;
            (registry.join(&mut store, world, session, seed)).unwrap();
        }
        (store, registry, world)
    }

    /// Tier `n`'s plan made at `depth` and zone `level`, a vault tier or not, its lair's P at `p`.
    pub(crate) fn tier(
        registry: &mut Registry,
        world: WorldId,
        n: u32,
        (depth, level, vault): (u32, u32, bool),
        p: [f32; 3],
    ) {
        let data = &DelveData::builtin().plan;
        let instance = registry.instance_mut(world).unwrap();
        let made = plan::plan_of(instance, n).unwrap();
        let delve = instance.delve.as_mut().unwrap();
        let made = plan::TierPlan {
            depth,
            level,
            vault,
            ..made
        };
        delve.plans.set(data, made);
        let path = TierPath {
            lair: p,
            ..TierPath::default()
        };
        delve.path.tiers.insert(n, path);
    }

    pub(crate) fn put(registry: &mut Registry, world: WorldId, session: SessionId, at: [f32; 3]) {
        let instance = registry.instance_mut(world).unwrap();
        let player = instance.sim.players.get_mut(&session).unwrap();
        player.position = Position::new(at[0], at[1], at[2]);
    }

    pub(crate) fn entity(registry: &Registry, session: SessionId) -> EntityId {
        registry.player(session).unwrap().entity
    }

    /// The loot `events` gave, by owner and item: each cube once, its count.
    pub(crate) fn given(events: &[Outgoing]) -> BTreeMap<(EntityId, String), u32> {
        let mut seen = std::collections::BTreeSet::new();
        let mut given = BTreeMap::new();
        for outgoing in events {
            let (WorldEvent::LootSpawned(cube) | WorldEvent::LootCollected(cube)) = &outgoing.event
            else {
                continue;
            };
            if seen.insert(cube.cube) {
                *given.entry((cube.owner, cube.prefab.clone())).or_insert(0) += cube.count;
            }
        }
        given
    }

    /// The install's world content, or `None` without `TRV_INSTALL` (printed).
    pub(crate) fn installed() -> Option<WorldContent> {
        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            eprintln!("TRV_INSTALL is not set: the install's part skipped");
            return None;
        };
        let install = libretrv_content::Install::open(root).unwrap();
        Some(WorldContent::from_install(&install, "en").unwrap())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::time::Instant;

    use libretrv_content::tables::{LootSpec, Prefab, item_rarity, item_type};

    use super::testing::{ALICE, BOB, CAROL, entity, given, installed, item, put, tier, world};
    use super::*;
    use crate::delves::hooks;
    use crate::delves::service::{PlayerData, TierRecord};
    use crate::dungeon_runs::Prop;
    use crate::inventory::ItemData;

    /// The install's chests rolled seeded at the capture's depths 23, 63 and 116 (zones 1, 7, 12):
    /// the prefab of the depth's band, its 0x4E f7 pieces (1/2/3, 3/4/5, 1) and f19 reach (FACT),
    /// each a piece its wearer wears of its source's rarity row (zone 1: standard Epic or
    /// Legendary, heavy all Legendary), and the non-gear counts.
    fn install_rolls(content: &WorldContent) {
        let chests = &data().chests;
        let wearer = Wearer::of_types(&[item_type::WEAPON_MELEE]);
        let worn = drops::wears(&wearer);
        let sources = [
            ChestSource::Standard,
            ChestSource::Heavy,
            ChestSource::Personal,
        ];
        for ((depth, zone), band) in [(23, 1), (63, 7), (116, 12)].into_iter().zip(1..) {
            for source in sources {
                let heavy = source == ChestSource::Heavy;
                let prefab = match source {
                    ChestSource::Personal => chests.personal.clone(),
                    _ => chests.prefab(heavy, depth),
                };
                let want = match source {
                    ChestSource::Standard => band,
                    ChestSource::Heavy => band + 2,
                    ChestSource::Personal => 1,
                };
                if source != ChestSource::Personal {
                    assert!(
                        prefab.ends_with(&format!("_0{band}")),
                        "{prefab} at {depth}"
                    );
                }
                let spec = content.prefabs.get(&prefab).and_then(|p| p.loot).unwrap();
                assert_eq!(
                    (spec.count as u32, spec.reach),
                    (want, chests.reach.of(source))
                );
                let mut rarities = BTreeSet::new();
                for seed in 0..30 {
                    let roll = ChestRoll {
                        source,
                        depth,
                        zone,
                        pieces: want,
                        present: true,
                        boss: "",
                    };
                    let (drawn, gear) = chest_items(content, &roll, (Some(&wearer), 0.0), seed);
                    assert_eq!(gear, want as usize, "{prefab} seed {seed}");
                    for piece in &drawn.items[..gear] {
                        assert!(worn(content.items.get(&piece.prefab).unwrap()), "{piece:?}");
                        let ItemData::Gear(data) = &piece.data else {
                            panic!("{piece:?}");
                        };
                        rarities.insert(data.rarity);
                    }
                    let count = |item: &str| {
                        let rest = drawn.items[gear..]
                            .iter()
                            .filter(|stack| stack.prefab == item);
                        rest.map(|stack| stack.count).sum::<u32>()
                    };
                    let geodes = (depth / 10).max(5) * if heavy { 3 } else { 1 };
                    let caches = if heavy { depth / 10 } else { 0 };
                    assert_eq!(count(&chests.geodes.item), geodes);
                    assert_eq!(count(&chests.caches.item), caches);
                    assert_eq!(count(&chests.warpseed.item), 1);
                }
                let allowed = match (zone, source) {
                    (1, ChestSource::Heavy) => vec![item_rarity::LEGENDARY],
                    (1, _) => vec![item_rarity::EPIC, item_rarity::LEGENDARY],
                    _ => vec![
                        item_rarity::LEGENDARY,
                        item_rarity::RESPLENDENT,
                        item_rarity::SHADOW1,
                    ],
                };
                assert!(
                    rarities.iter().all(|r| allowed.contains(r)),
                    "{prefab}: {rarities:?}"
                );
            }
        }
    }

    /// Plan D6a test 1, the chests:
    /// - the install's rolls ([`install_rolls`], with `TRV_INSTALL`);
    /// - the boss-death hook stands the tier's chest at P + (0.5, 0, 0.5), the band's prefab, its
    ///   tags and health, once (a second death keeps it); a vault tier's heavy one;
    /// - broken, it pays each player within its f19 its own roll, the breaker first: the present
    ///   one the chance rolls' items besides, the one present under half the boss fight none and
    ///   `$Delve_Loot_WasntPresentForMajorityOfBossBattle`; the one past f19 nothing;
    /// - a tier whose power rank the players lack pays nothing and says
    ///   `$Requirement_LootLevelDetailed` with the rank;
    /// - in a world of the t2 tag a Personalized Chest stands beside the chest at about 10 % a
    ///   tier, the placer's first, hidden from the others.
    #[test]
    fn chests_stand_at_the_boss_death_and_pay_each_looter_its_own_roll() {
        if let Some(content) = installed() {
            install_rolls(&content);
        }
        let chests = &data().chests;
        let items = vec![
            item(&chests.geodes.item),
            item(&chests.caches.item),
            item(&chests.warpseed.item),
            item(&chests.trophy_case.item),
        ];
        let loot = |count: f32, reach: f32| LootSpec {
            count,
            floor: item_rarity::EPIC,
            reach,
        };
        let standard = Prefab {
            path: chests.prefab(false, 23),
            loot: Some(loot(1.0, 20.0)),
            ..Prefab::default()
        };
        let (_store, mut registry, world) = world(items, vec![standard]);
        let mut now = Instant::now();
        let p = [50.0, 32.0, 80.0];
        tier(&mut registry, world, 0, (23, 1, false), p);
        let at = offset(p, [0.5, 0.0, 0.5]);
        put(&mut registry, world, ALICE, offset(at, [1.0, 0.0, 0.0]));
        put(&mut registry, world, BOB, offset(at, [0.0, 0.0, 19.0]));
        put(&mut registry, world, CAROL, offset(at, [0.0, 0.0, 21.0]));
        for session in [ALICE, BOB, CAROL] {
            let _ = hooks::teleported(registry.instance_mut(world).unwrap(), session, now);
        }
        for _ in 0..65 {
            now += std::time::Duration::from_millis(40);
            let _ = registry.tick(now);
        }

        // The hook stands it once, told to those who see its column.
        let instance = registry.instance_mut(world).unwrap();
        let told = hooks::on_boss_death(instance, 0, EntityId(999), now);
        let _ = hooks::on_boss_death(instance, 0, EntityId(999), now);
        let standing: Vec<_> = (instance.devices())
            .filter(|(_, device)| matches!(device.kind, DeviceKind::Chest { .. }))
            .map(|(id, device)| (id, device.prefab.clone(), instance.sim.ents.place[&id].at))
            .collect();
        let [(chest, prefab, place)] = standing.as_slice() else {
            panic!("{standing:?}");
        };
        assert_eq!(
            (prefab.as_str(), *place),
            ("gameplay/chest_delve_standard_01", at)
        );
        let record = told.iter().find_map(|outgoing| match &outgoing.event {
            WorldEvent::Delve(DelveEvent::Spawn { entity, record, .. }) if entity == chest => {
                Some(record)
            }
            _ => None,
        });
        let tags = vec!["Delve Objective".to_owned(), "tier1".to_owned()];
        let parts = [CommonPart::Tags(tags), CommonPart::Health(3.0)].map(Part::Common);
        assert_eq!(
            record.map(|record| record.parts.as_slice()),
            Some(&parts[..])
        );

        // Alice was there the whole boss fight, bob 40 % of it; carol stands past f19.
        let (alice, bob) = (entity(&registry, ALICE), entity(&registry, BOB));
        let instance = registry.instance_mut(world).unwrap();
        let state = instance.delve.as_mut().unwrap().service_mut().state_mut();
        let present = |player: EntityId, ms: i64| PlayerData {
            player: player.0.cast_signed(),
            presence_ms: ms,
            ..PlayerData::default()
        };
        if !state.tiers.iter().any(|record| record.tier == 0) {
            state.tiers.push(TierRecord::default());
        }
        let record = state
            .tiers
            .iter_mut()
            .find(|record| record.tier == 0)
            .unwrap();
        *record = TierRecord {
            tier: 0,
            path_start_ms: 1_000,
            path_end_ms: 2_000,
            boss_start_ms: 2_000,
            boss_end_ms: 3_000,
            players: vec![present(alice, 1_000), present(bob, 400)],
            ..record.clone()
        };
        let broke = |registry: &mut Registry, chest: EntityId, heavy: bool| {
            let instance = registry.instance_mut(world).unwrap();
            let at = instance.sim.ents.place[&chest].at;
            instance.sim.broken.push(Broken {
                entity: chest,
                prop: Prop::Delve(DeviceKind::Chest { heavy }),
                by: ALICE,
                broke: now,
                at,
            });
            registry.drop_broken_chests(world, now)
        };
        let told = broke(&mut registry, *chest, false);
        let paid = given(&told);
        let carol = entity(&registry, CAROL);
        assert!(paid.keys().all(|(owner, _)| *owner != carol), "{paid:?}");
        for owner in [alice, bob] {
            assert_eq!(paid.get(&(owner, chests.geodes.item.clone())), Some(&5));
            assert_eq!(paid.get(&(owner, chests.warpseed.item.clone())), Some(&1));
        }
        assert!(!paid.contains_key(&(bob, chests.trophy_case.item.clone())));
        let absent = |to: SessionId| {
            told.iter().any(|outgoing| {
                outgoing.to == to
                    && matches!(&outgoing.event,
                WorldEvent::Delve(DelveEvent::Info { key, .. }) if *key == chests.presence.absent)
            })
        };
        assert_eq!([ALICE, BOB, CAROL].map(absent), [false, true, false]);

        // Tier 1 at zone 13 asks power rank 15,000 of the players' 1,000; a vault tier's chest is
        // the heavy one.
        let p = [882.0, 32.0, 80.0];
        tier(&mut registry, world, 1, (63, 13, true), p);
        for session in [ALICE, BOB, CAROL] {
            put(&mut registry, world, session, p);
        }
        let instance = registry.instance_mut(world).unwrap();
        let _ = hooks::on_boss_death(instance, 1, EntityId(998), now);
        let heavy = (instance.devices())
            .find(|(_, device)| {
                device.tier == 1 && device.kind == DeviceKind::Chest { heavy: true }
            })
            .map(|(id, device)| (id, device.prefab.clone()));
        let (heavy, prefab) = heavy.unwrap();
        assert_eq!(prefab, "gameplay/chest_delve_lootlevel_02");
        let told = broke(&mut registry, heavy, true);
        assert_eq!(given(&told), BTreeMap::new());
        let mut refused: Vec<_> = (told.iter())
            .filter_map(|outgoing| match &outgoing.event {
                WorldEvent::Delve(DelveEvent::Loc { key, args, .. }) => {
                    Some((outgoing.to, key.as_str(), args.clone()))
                }
                _ => None,
            })
            .collect();
        refused.sort_by_key(|(to, ..)| *to);
        let rank = vec!["15000".to_owned()];
        let key = "$Requirement_LootLevelDetailed";
        assert_eq!(
            refused,
            [ALICE, BOB, CAROL].map(|to| (to, key, rank.clone()))
        );

        // The t2 tag: a Personalized Chest at about 10 % of 100 tiers, alice's first.
        let instance = registry.instance_mut(world).unwrap();
        let delve = instance.delve.as_mut().unwrap();
        delve.order.forced.push(super::super::ForcedEntry {
            name: data().personal.tag.clone(),
            location: 13,
            frequency: 2,
        });
        let mut owners = Vec::new();
        for n in 2..102 {
            let plan = plan::plan_of(instance, n).unwrap();
            let before: BTreeSet<EntityId> = instance.devices().map(|(id, _)| id).collect();
            let _ = personal_chest(instance, &plan, [832.0 * n as f32, 32.0, 80.0]);
            let made = (instance.devices()).filter(|(id, _)| !before.contains(id));
            for (_, device) in made {
                let DeviceState::Chest(state) = &device.state else {
                    panic!("{device:?}");
                };
                assert_eq!(device.prefab, chests.personal);
                let owner = state.owner.unwrap();
                let hidden = [ALICE, BOB, CAROL].map(|session| hidden_from(device, session));
                assert_eq!(hidden, [ALICE, BOB, CAROL].map(|session| session != owner));
                owners.push(owner);
            }
        }
        assert!((4..=18).contains(&owners.len()), "{owners:?}");
        assert_eq!(owners.first(), Some(&ALICE));
    }
}

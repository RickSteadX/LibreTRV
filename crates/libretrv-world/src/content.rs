//! The game content the world needs: the block palette, the items that place objects, the class
//! table with each class's level records, the item catalog, the power rank table, the gem
//! tiers, the class abilities' uses, the one table of prefabs with what the world reads of
//! them (the attacks, the mobs' kinds and the props' health), the recipes, stations,
//! professions and claims crafting reads, fishing's tables, and the rules of trading and the
//! Marketplace.

use libretrv_content::Install;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use libretrv_content::tables::{
    self, AbilityUse, AbilityUses, BlockAttacks, Claims, ClassChannels, ClassGear, CreatureKeys,
    CreatureShots, CreatureSwings, DeconstructBook, FishingBook, FloorSets, GemDusts, GemInsurance,
    GemSlots, GemTiers, ItemCatalog, ItemUpgrades, LanguageTable, MasteryTable, MoveKeys,
    Multipliers, Plants, PortalBook, PowerRankTable, Prefabs, Professions, ProgressionSystems,
    Readiness, RecipeBook, ShotKeys, StationBook, ThrowPoints,
};
use libretrv_content::tables::{
    Activities, Appearance, AppearancePools, Auction, BadgeTable, Challenges, DailyBonuses,
    FuelDefs, LeaderboardTable, LoginSchedule, NpcBrains, NpcStores, StarBarTiers, StatRanges,
    UpgradeTrees, VisibilityGates, appearance_type, item_type,
};

use crate::block::BlockCatalog;
use crate::class::ClassCatalog;
use crate::dungeons::KitClass;
use crate::error::WorldError;
use crate::forge::AuraBook;
use crate::loot_tags::LootTags;
use crate::lootbox::{LootboxBook, LootboxData};
use crate::objects::ObjectCatalog;
use crate::trade::TradingData;
use crate::welcome_back::WelcomeBack;

/// Block palette, object items, class table and levels, item catalog, power rank table and gem
/// tiers, shared by every instance.
#[derive(Clone, Debug)]
pub struct WorldContent {
    /// The block palette.
    pub blocks: BlockCatalog,
    /// The classes players may switch to.
    pub classes: ClassCatalog,
    /// The held items that place objects ([`ObjectCatalog`]); empty unless given.
    pub objects: ObjectCatalog,
    /// What each item prefab is ([`ItemCatalog`]), which the inventory asks how items stack and
    /// where they go ([`crate::Inventory`]); empty unless given. Shared with trvd's player
    /// builder, whose item bodies read it.
    pub items: Arc<ItemCatalog>,
    /// Each gem tier's highest level ([`GemTiers`]); empty unless given.
    pub gem_tiers: GemTiers,
    /// Each gem colour's dust and amber ([`GemDusts`]); empty unless read or given.
    pub gem_dusts: GemDusts,
    /// The boosters the Gems tab offers ([`GemInsurance`]); empty unless read or given.
    pub gem_insurance: GemInsurance,
    /// The gem slots every class has ([`GemSlots`], `crate::sockets`); empty unless given.
    pub gem_slots: GemSlots,
    /// Each class's gear table by file stem ([`ClassGear`]): the weapon types it equips
    /// ([`crate::gear`]), its level records and its armor sources ([`crate::stats`]); empty unless
    /// given, when a class equips only what any class does and its level adds its power rank
    /// alone.
    pub class_gear: BTreeMap<String, ClassGear>,
    /// The power rank of each key ([`PowerRankTable`], [`crate::stats`]); empty unless given,
    /// when every key's power rank is 0.
    pub power_ranks: PowerRankTable,
    /// The TRV mastery track ([`MasteryTable`], [`crate::progress::Mastery`]);
    /// empty unless given, when no mastery level gives a power rank.
    pub mastery: MasteryTable,
    /// The collectables' mastery multipliers ([`Multipliers`]); every key at 1 unless read or
    /// given.
    pub multipliers: Multipliers,
    /// The Geode mastery track ([`MasteryTable`], [`crate::stats::Source::GeodeMastery`]); empty
    /// unless read or given, when no Geode level gives anything.
    pub geode_mastery: MasteryTable,
    /// The collectables' Geode mastery multipliers; every key at 1 unless read or given (the
    /// install's give a key it does not list 0).
    pub geode_multipliers: Multipliers,
    /// The PvP track, Battle Level ([`MasteryTable`], [`crate::stats::Source::PvpMastery`]); empty
    /// unless read or given, when no Battle Level gives anything.
    pub pvp_mastery: MasteryTable,
    /// The loot pools' styles by item type, each appearance's type its item type's where it
    /// names none, which an admin's random piece draws its look from; empty unless read or given.
    pub styles: BTreeMap<i64, Vec<Appearance>>,
    /// The same styles by item type and by their group in the pool (`Legendary`, `Highlands`,
    /// `Hat Style Vault`, ...), which a made piece draws its look from
    /// ([`crate::drops::look_of`]); empty unless read or given.
    pub style_groups: BTreeMap<i64, BTreeMap<String, Vec<Appearance>>>,
    /// The display names of the items and the loot pools' looks, the tower's texts, the names
    /// of a club's world and the roster mobs' ([`WorldContent::mob_name`]), from the language
    /// table; empty unless given ([`WorldContent::find_items`] then matches prefabs alone).
    pub names: BTreeMap<String, String>,
    /// What each mob of the data's roster is from its prefab ([`crate::mobs::MobKind::of`]),
    /// for those whose prefab is a creature's; empty unless read from the install, when every mob
    /// is born a plain melee mob.
    pub mob_kinds: BTreeMap<crate::data::MobId, crate::mobs::MobKind>,
    /// What each class ability does when used, and whether the engine can run all of it
    /// ([`AbilityUses`], assessed against [`WorldContent::prefabs`]
    /// when loaded), which the ability engine runs on the world's tick. Read from the install
    /// ([`WorldContent::from_install`]) or given ([`WorldContent::with_abilities`]); empty
    /// otherwise, when no ability is engine-ready.
    pub abilities: AbilityUses,
    /// The one table of prefabs ([`Prefabs`]): every ability prefab and what it reaches, and
    /// the prefabs of the roster, the dungeon props, the community chests and the allies; read
    /// with [`WorldContent::abilities`] or given.
    pub prefabs: Prefabs,
    /// What the abilities' attacks do ([`BlockAttacks::of`]), which a boss's moves are weighed
    /// by; empty unless read.
    pub attacks: BlockAttacks,
    /// Where each class's throws leave its model ([`ThrowPoints`]); empty unless read, when every
    /// class throws from the default.
    pub throw_points: ThrowPoints,
    /// When the creatures of [`WorldContent::prefabs`] that shoot fire ([`CreatureShots`]); empty
    /// unless read, when a minion's use fires nothing.
    pub shots: CreatureShots,
    /// When the walking creatures of [`WorldContent::prefabs`] swing ([`CreatureSwings`]); empty
    /// unless read, when a walker's use hits nothing.
    pub swings: CreatureSwings,
    /// The class bars' held channels posed on each rig they play on ([`ClassChannels`]);
    /// empty unless read, when a player's channel never ticks.
    pub channels: ClassChannels,
    /// When the animations a 0x2BA plays on a creature of [`WorldContent::prefabs`] reach its text
    /// keys ([`CreatureKeys`]); empty unless read, when a played animation fires no key.
    pub keys: CreatureKeys,
    /// The text keys a player's shooters play ([`ShotKeys`]); empty unless read, when a shot fires
    /// no key.
    pub shot_keys: ShotKeys,
    /// The text keys a player's animated uses play ([`MoveKeys`]); empty unless read, when each
    /// fires its state's name at its begin.
    pub move_keys: MoveKeys,
    /// The mobs, biomes and tiers of the data files ([`crate::data`]): the built-in ones.
    pub data: Arc<crate::data::Data>,
    /// Every recipe the client loads ([`RecipeBook`]); empty unless read or given.
    pub recipes: RecipeBook,
    /// The groups of each collection table, by the table's kind (`mount` for
    /// `prefabs/collections/collection_mount`; [`tables::collection_groups`]), which the store
    /// lists from; empty unless read.
    pub collections: BTreeMap<String, Vec<(String, Vec<String>)>>,
    /// The crafting stations by prefab path ([`StationBook`]); empty unless read or given.
    pub stations: StationBook,
    /// The placed portals by prefab path ([`PortalBook`]): where a placed portal leads; empty
    /// unless read or given.
    pub portals: PortalBook,
    /// The gear upgrade costs ([`ItemUpgrades`]); empty unless read or given.
    pub upgrades: ItemUpgrades,
    /// The modules' and geode companions' upgrade trees ([`UpgradeTrees`]); empty unless read
    /// or given.
    pub upgrade_trees: UpgradeTrees,
    /// The geode companions' NPCs and their node effects' module values (G8b,
    /// `crate::geode::companion`); empty unless read or given.
    pub companions: crate::geode::companion::CompanionContent,
    /// The Loot Collector's yields ([`DeconstructBook`]); empty unless read or given.
    pub deconstruct: DeconstructBook,
    /// The Enchanted Forge's aura rotations ([`AuraBook`]); empty unless read or given.
    pub auras: AuraBook,
    /// The professions' tiers ([`Professions`]); empty unless read or given.
    pub professions: Professions,
    /// What each claim grants ([`Claims`]); empty unless read or given.
    pub claims: Claims,
    /// The claims the Star Bar's fills pay ([`StarBarTiers`]); empty unless read or given.
    pub star_bar: StarBarTiers,
    /// The stat ranges of each `SetStatRescaler` mode ([`StatRanges`]); empty unless read or
    /// given.
    pub stat_ranges: StatRanges,
    /// The weekdays' Daily Bonus stat rows ([`DailyBonuses`]); empty unless read or given.
    pub daily_bonus: DailyBonuses,
    /// The club levels (`prefabs/club/levels`); none unless read or given.
    pub club_levels: libretrv_content::tables::ClubLevels,
    /// The hourly challenges and their daily claims ([`Challenges`]); empty unless read or given.
    pub challenges: Challenges,
    /// The New Player Rewards' days ([`LoginSchedule`]); none unless read or given.
    pub new_player: Option<LoginSchedule>,
    /// The Shadow Tower's floor sets ([`FloorSets`]), which a Titan's birth takes its level, world
    /// tags and name from ([`WorldContent::titan_seed`]); empty unless read or given.
    pub floor_sets: FloorSets,
    /// The items a vault's lock takes at any difficulty, a Shadow Tower vault's and the Everdark
    /// Vault's ([`crate::locks`]): the world host takes an interaction naming one for a key's use.
    /// Empty unless read.
    pub vault_keys: Vec<String>,
    /// The tables behind the lockboxes' loot tags ([`LootboxBook`]); empty unless read or given.
    pub lootboxes: LootboxBook,
    /// The texts and images a store product may show ([`Shown`]); empty unless read.
    pub shown: Shown,
    /// What the loot items' and the dungeon chests' tags hold ([`LootTags`]): the built-in file's
    /// unless given.
    pub loot_tags: LootTags,
    /// The fuel definitions ([`FuelDefs`], [`crate::fuel`]); empty unless read or given, when no
    /// pool changes.
    pub fuels: FuelDefs,
    /// Gardening's tables ([`Plants`], [`crate::garden`]); empty unless read or given.
    pub plants: Plants,
    /// Fishing's tables ([`FishingBook`], [`crate::fishing`]); empty unless read or given.
    pub fishing: FishingBook,
    /// The badges' groups, tiers and rewards ([`BadgeTable`]); empty unless read or given.
    pub badges: BadgeTable,
    /// The leaderboards ([`LeaderboardTable`]); empty unless read or given.
    pub leaderboards: LeaderboardTable,
    /// The progression systems by name, the Star Chart's `standard` among them
    /// ([`ProgressionSystems`], [`crate::progression`]); empty unless read or given.
    pub progression: ProgressionSystems,
    /// The Marketplace's files ([`Auction`], [`crate::market`]); empty lists and the 103-457 tax
    /// unless read or given.
    pub auction: Auction,
    /// data/trading.yaml ([`TradingData`]): the built-in file's.
    pub trading: TradingData,
    /// The TRV mastery a trading post asks (its 0x1DE, [`crate::trade::post_mastery`]); `None`
    /// unless read, when no post asks any (and without an install there is no post).
    pub trade_post_mastery: Option<u32>,
    /// The activities, their limits and the adventure givers ([`Activities`]); empty unless read
    /// or given.
    pub activities: Arc<Activities>,
    /// The brain class of every NPC creature prefab ([`NpcBrains`]), which a placed creature's
    /// spawn adds the running of; empty unless read or given.
    pub npc_brains: Arc<NpcBrains>,
    /// Every NPC and placeable store prefab by how many catalogs it holds inline
    /// ([`NpcStores`]): a placed store trvd has no catalog for is not shown; empty unless read or
    /// given.
    pub npc_stores: Arc<NpcStores>,
    /// The conveyances that put their rider in a form on foot
    /// ([`crate::conveyance_forms`]); none unless read or given.
    pub forms: crate::conveyance_forms::ConveyanceForms,
    /// Every NPC and placeable prefab whose interaction requirement decides who sees it
    /// ([`VisibilityGates`]); empty unless read or given.
    pub visibility: Arc<VisibilityGates>,
    /// Cranny's Welcome Back crates' collectables by item path
    /// ([`crate::welcome_back::crate_pools`]); none unless read or given.
    pub welcome_crates: BTreeMap<String, Vec<(i64, String)>>,
    /// The Geode suit's module tools' install facts the engine does not read (G10a,
    /// `crate::geode::tools`): their hooks, module modifiers and crystal harvesters; none unless
    /// read or given.
    pub tools: crate::geode::tools::ToolsContent,
    /// The Geode suit's Rocket Boots, the prefab `data/geode/ncharge.yaml` names
    /// ([`crate::geode::ncharge`]): what their thrust spends; none unless read or given, when a
    /// thrust spends nothing.
    pub thruster: Option<libretrv_content::tables::Thruster>,
    /// The omni tool's beam (G5, `crate::geode::gather`): the install's
    /// `abilities/discovery/omni_tool` 0x36A; `None` without it.
    pub omni: Option<libretrv_content::tables::Omni>,
    /// The Egg Incubator's and the Reliquary Revealer's slot unlockers (G9b,
    /// `crate::geode::timed_loot`): the install's lists; none unless read or given.
    pub timed_unlockers: crate::geode::timed_loot::Unlockers,
    /// The suit modules' upgrades and the Space Expanders (G8a, `crate::geode::loadout`): the
    /// install's `prefabs/upgrade/upgrades` and loadout.yaml's `unlockers`; none unless read or
    /// given.
    pub suit: crate::geode::loadout::SuitContent,
}

impl WorldContent {
    /// Content from catalogs built elsewhere (fixtures), with none of the tables the `with_`
    /// builders add ([`WorldContent::with_items`] and the rest).
    pub fn new(blocks: BlockCatalog, classes: ClassCatalog) -> Self {
        Self {
            blocks,
            classes,
            objects: ObjectCatalog::default(),
            items: Arc::default(),
            gem_tiers: GemTiers::default(),
            gem_dusts: GemDusts::default(),
            gem_insurance: GemInsurance::default(),
            gem_slots: GemSlots::default(),
            class_gear: BTreeMap::new(),
            power_ranks: PowerRankTable::default(),
            mastery: MasteryTable::default(),
            multipliers: Multipliers::default(),
            geode_mastery: MasteryTable::default(),
            geode_multipliers: Multipliers::default(),
            pvp_mastery: MasteryTable::default(),
            styles: BTreeMap::new(),
            style_groups: BTreeMap::new(),
            names: BTreeMap::new(),
            mob_kinds: BTreeMap::new(),
            abilities: AbilityUses::default(),
            prefabs: Prefabs::default(),
            attacks: BlockAttacks::default(),
            throw_points: ThrowPoints::default(),
            shots: CreatureShots::default(),
            swings: CreatureSwings::default(),
            channels: ClassChannels::default(),
            keys: CreatureKeys::default(),
            shot_keys: ShotKeys::default(),
            move_keys: MoveKeys::default(),
            data: Arc::clone(crate::data::Data::builtin()),
            recipes: RecipeBook::default(),
            collections: BTreeMap::new(),
            stations: StationBook::default(),
            portals: PortalBook::default(),
            upgrades: ItemUpgrades::default(),
            upgrade_trees: UpgradeTrees::default(),
            companions: crate::geode::companion::CompanionContent::default(),
            deconstruct: DeconstructBook::default(),
            auras: AuraBook::default(),
            professions: Professions::default(),
            claims: Claims::default(),
            star_bar: StarBarTiers::default(),
            stat_ranges: StatRanges::default(),
            daily_bonus: DailyBonuses::default(),
            club_levels: libretrv_content::tables::ClubLevels::default(),
            challenges: Challenges::default(),
            new_player: None,
            floor_sets: FloorSets::default(),
            vault_keys: Vec::new(),
            lootboxes: LootboxBook::default(),
            shown: Shown::default(),
            loot_tags: LootTags::builtin().clone(),
            fuels: FuelDefs::default(),
            plants: Plants::default(),
            fishing: FishingBook::default(),
            badges: BadgeTable::default(),
            leaderboards: LeaderboardTable::default(),
            progression: ProgressionSystems::default(),
            auction: Auction::default(),
            trading: TradingData::builtin().clone(),
            trade_post_mastery: None,
            activities: Arc::default(),
            npc_brains: Arc::default(),
            npc_stores: Arc::default(),
            forms: crate::conveyance_forms::ConveyanceForms::default(),
            visibility: Arc::default(),
            welcome_crates: BTreeMap::new(),
            tools: crate::geode::tools::ToolsContent::default(),
            thruster: None,
            omni: None,
            timed_unlockers: crate::geode::timed_loot::Unlockers::default(),
            suit: crate::geode::loadout::SuitContent::default(),
        }
    }

    /// This content with `abilities` as the class abilities' uses.
    #[must_use]
    pub fn with_abilities(mut self, abilities: AbilityUses) -> Self {
        self.abilities = abilities;
        self
    }

    /// This content with `prefabs` as its table of prefabs.
    #[must_use]
    pub fn with_prefabs(mut self, prefabs: Prefabs) -> Self {
        self.prefabs = prefabs;
        self
    }

    /// The hits a chest of a dungeon of `class` takes: its prefab's MaxHealth in whole hits
    /// (FACT, the lair chest's stat 2 is 3; OBSERVED, S1's chest broke at the third hit); 0 when
    /// the table lacks it, and then the chest has no vitals and no hit breaks it.
    #[must_use]
    pub fn chest_health(&self, class: KitClass) -> u8 {
        whole_hits(self.prefabs.get(self.data.prop_prefab(chest(class))))
    }

    /// How many slots a community chest holds: as many as its prefab's FlatInventory (0x16 f0;
    /// FACT, the install: 16), where the ServiceInventory it uses has no size of its own (ours,
    /// `crate::chests`); 0 when the table lacks its prefab.
    #[must_use]
    pub fn chest_slots(&self) -> usize {
        let chest = self.prefabs.get(crate::chests::COMMUNITY_CHESTS[0]);
        chest.and_then(|prefab| prefab.slots).unwrap_or(0)
    }

    /// What chest a placed object of prefab `path` is: a community chest by its path, a club's by
    /// its prefab's 0xD8 f0 ([`crate::chests::ChestKind`]); `None` for any other object.
    #[must_use]
    pub fn chest_kind(&self, path: &str) -> Option<crate::chests::ChestKind> {
        use crate::chests::ChestKind;
        if crate::chests::is_community_chest(path) {
            return Some(ChestKind::Community);
        }
        let number = self.prefabs.get(path)?.chest_kind?;
        ChestKind::of_number(number).filter(|kind| *kind != ChestKind::Community)
    }

    /// The seed of the data's mob `kind` of `role` at zone level `level`: its tier's health
    /// and stats by its prefab ([`crate::mobs::TierStats`]; its kind's prefab, else the
    /// table's) with what is known of its kind; a Titan's or its summon's own health and stats at
    /// that level in place of the tier's (shadow_tower.yaml's `titan_stats`,
    /// [`crate::tower::TitanStats::at`]).
    #[must_use]
    pub fn mob_seed(
        &self,
        kind: crate::data::MobId,
        level: u8,
        role: crate::mobs::MobRole,
    ) -> crate::mobs::MobSeed {
        let mob = self.data.mob(kind);
        let known = self.mob_kinds.get(&kind);
        let prefab = self.mob_prefab(kind);
        let seed =
            crate::mobs::MobSeed::of_tier(mob.name.as_str(), &self.data, level, role, prefab);
        let seed = match known {
            Some(known) => seed.with_kind(known),
            None => seed,
        };
        let numbers = &crate::tower::TowerData::builtin().titan_stats;
        let seed = match numbers.at(self.data.mob_tiers(), &mob.prefab, level) {
            Some(numbers) => seed.with_numbers(&numbers),
            None => seed,
        };
        // A mob of its own numbers whatever the level (mob_tiers.yaml's `fixed`).
        match self.data.mob_tiers().fixed(&mob.prefab) {
            Some(fixed) => {
                let mut seed = seed.with_numbers(&fixed.numbers(None));
                seed.level = Some(i32::from(fixed.level));
                seed
            }
            None => seed,
        }
    }

    /// The health of the data's mob `kind` born outside a tiered world where its roster row asks
    /// for its own ([`crate::data::Mob::own_health`]): its prefab's MaxHealth.
    #[must_use]
    pub fn own_health(&self, kind: crate::data::MobId) -> Option<f64> {
        let own = self.data.mob(kind).own_health;
        let most = own.then(|| self.mob_prefab(kind)?.max_health()).flatten();
        most.map(f64::from)
    }

    /// The prefab of the data's mob `kind`: its kind's where the world knows it, else the table's.
    #[must_use]
    pub fn mob_prefab(&self, kind: crate::data::MobId) -> Option<&tables::Prefab> {
        let known = self.mob_kinds.get(&kind).map(|known| &*known.prefab);
        known.or_else(|| self.prefabs.get(&self.data.mob(kind).prefab))
    }

    /// The language key a dungeon quest names the data's mob `kind` by, as a large dungeon's boss
    /// when `large` ([`crate::kill_quests`]; the client fills `$Quest_KillDescription` with its
    /// text, and shows a key its language lacks as it is, FACT `FUN_14085b270`,
    /// `FUN_140829480`): mobs.yaml's `large_name_key` or `name_key`, else the first of its
    /// prefab's file's key (`$fae_darkfae_king_boss`: the install names its creatures so) and its
    /// brain's (0x56 f4) that [`WorldContent::names`] holds, else the file's.
    #[must_use]
    pub fn mob_name(&self, kind: crate::data::MobId, large: bool) -> String {
        let mob = self.data.mob(kind);
        let given = large.then_some(&mob.large_name_key).into_iter();
        if let Some(key) = given.chain([&mob.name_key]).flatten().next() {
            return key.clone();
        }
        let file = file_name_key(&mob.prefab);
        let brain = self.mob_prefab(kind).and_then(|prefab| prefab.name.clone());
        let mut named = [Some(file.clone()), brain].into_iter().flatten();
        named
            .find(|key| self.names.contains_key(key))
            .unwrap_or(file)
    }

    /// The seed of an open-ground resident of the data's mob `kind` of `role` at zone level
    /// `level` ([`WorldContent::mob_seed`]), affixed as its mob_tiers.yaml `fixed` row's affixes
    /// draw for `key`: the same for the same key.
    #[must_use]
    pub fn resident_seed(
        &self,
        kind: crate::data::MobId,
        level: u8,
        role: crate::mobs::MobRole,
        key: u64,
    ) -> crate::mobs::MobSeed {
        let seed = self.mob_seed(kind, level, role);
        let fixed = self.data.mob_tiers().fixed(&self.data.mob(kind).prefab);
        let Some(fixed) = fixed else {
            return seed;
        };
        let unit = |salt: u64| {
            let bits = crate::worldgen::mix(key ^ salt) >> 11;
            bits as f64 / (1u64 << 53) as f64
        };
        let (scale, affix) = fixed.affix([unit(0xaff1), unit(0xaff2)]);
        let numbers = affix.map(|affix| fixed.numbers(Some(affix)));
        seed.affixed(scale, numbers.as_ref())
    }

    /// The Titan of the Shadow Tower's floor `floor` (from 1) at `difficulty`, as its birth seeds
    /// it ([`WorldContent::mob_seed`]), with no name of its own (OBSERVED, 103-463 capture:
    /// no 0x56 f4 in 8 of 8 births); `None` for a floor the roster or the floor sets
    /// lack.
    #[must_use]
    pub fn titan_seed(
        &self,
        floor: usize,
        difficulty: crate::tower::Difficulty,
    ) -> Option<(crate::data::MobId, crate::mobs::MobSeed)> {
        let row = crate::tower::TowerData::builtin()
            .floors
            .get(floor.checked_sub(1)?)?;
        let set = self.floor_sets.set(&row.set)?;
        let level = set.levels.get(difficulty as usize)?;
        let kind = self.data.by_prefab(&row.titan)?;
        let zone = u8::try_from(level.levels[0]).ok()?;
        let mut seed = self.mob_seed(kind, zone, crate::mobs::MobRole::Boss);
        if let Some(f6) = row.search {
            seed = seed.searching(f6);
        }
        seed.level = Some(i32::from(zone));
        seed.tags.clone_from(&level.world_tags);
        let crowding = crate::tower::TowerData::builtin()
            .crowding
            .contains(&row.titan);
        seed.crowds = crowding && seed.prefab.as_ref().is_some_and(|prefab| prefab.crowds);
        seed.clamp = seed.prefab.as_ref().and_then(|prefab| prefab.clamp);
        Some((kind, seed))
    }

    /// This content with `lootboxes` as its lockboxes' tables.
    #[must_use]
    pub fn with_lootboxes(mut self, lootboxes: LootboxBook) -> Self {
        self.lootboxes = lootboxes;
        self
    }

    /// This content with `loot_tags` as what the loot tags hold.
    #[must_use]
    pub fn with_loot_tags(mut self, loot_tags: LootTags) -> Self {
        self.loot_tags = loot_tags;
        self
    }

    /// This content with `names` as its display names, by name key.
    #[must_use]
    pub fn with_names(mut self, names: BTreeMap<String, String>) -> Self {
        self.names = names;
        self
    }

    /// The display name of the item `def`.
    #[must_use]
    pub fn item_name(&self, def: &libretrv_content::tables::ItemDef) -> Option<&str> {
        self.names.get(&def.name_key).map(String::as_str)
    }

    /// This content with `objects` as its object items.
    #[must_use]
    pub fn with_objects(mut self, objects: ObjectCatalog) -> Self {
        self.objects = objects;
        self
    }

    /// This content with `items` as its item catalog.
    #[must_use]
    pub fn with_items(mut self, items: ItemCatalog) -> Self {
        self.items = Arc::new(items);
        self
    }

    /// This content with `fuels` as its fuel definitions.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn with_fuels(mut self, fuels: FuelDefs) -> Self {
        self.fuels = fuels;
        self
    }

    /// This content with `gem_tiers` as its gem tiers.
    #[must_use]
    pub fn with_gem_tiers(mut self, gem_tiers: GemTiers) -> Self {
        self.gem_tiers = gem_tiers;
        self
    }

    /// This content with `slots` as its gem slots.
    #[must_use]
    pub fn with_gem_slots(mut self, slots: GemSlots) -> Self {
        self.gem_slots = slots;
        self
    }

    /// This content with `gear` as its classes' gear tables, by file stem.
    #[must_use]
    pub fn with_class_gear(mut self, gear: BTreeMap<String, ClassGear>) -> Self {
        self.class_gear = gear;
        self
    }

    /// This content with `mastery` as its TRV mastery track.
    #[must_use]
    pub fn with_mastery(mut self, mastery: MasteryTable) -> Self {
        self.mastery = mastery;
        self
    }

    /// This content with `mastery` as its Geode mastery track and `multipliers` as its
    /// multipliers.
    #[must_use]
    pub fn with_geode_mastery(mut self, mastery: MasteryTable, multipliers: Multipliers) -> Self {
        (self.geode_mastery, self.geode_multipliers) = (mastery, multipliers);
        self
    }

    /// This content with `mastery` as its PvP track, Battle Level.
    #[must_use]
    pub fn with_pvp_mastery(mut self, mastery: MasteryTable) -> Self {
        self.pvp_mastery = mastery;
        self
    }

    /// This content with `ranks` as its power rank table.
    #[must_use]
    pub fn with_power_ranks(mut self, ranks: PowerRankTable) -> Self {
        self.power_ranks = ranks;
        self
    }

    /// Reads the block palette, the placeable items ([`BlockCatalog::with_items`],
    /// [`ObjectCatalog::from_items`]), the classes, the item catalog ([`ItemCatalog::load`]) and
    /// every other table the world needs from the user's install; only archive files are read,
    /// through libretrv-content.
    pub fn from_install(install: &Install, locale: &str) -> Result<Self, WorldError> {
        Self::from_install_with(install, locale, Vec::new())
    }

    /// [`WorldContent::from_install`] with `effects` in its table of prefabs too, and what they
    /// reach: the effects the host puts on players itself (trvd's event calendar's).
    pub fn from_install_with(
        install: &Install,
        locale: &str,
        effects: Vec<String>,
    ) -> Result<Self, WorldError> {
        let language = LanguageTable::load(install, locale)?;
        let classes = ClassCatalog::from_classes(&tables::load_classes(install, &language)?)?;
        let items = tables::load_placeable_items(install)?;
        let plants = Plants::load(install)?;
        let fishing = FishingBook::load(install)?;
        let pools = (fishing.pools.iter()).map(|(path, pool)| (path.as_str(), &pool.body[..]));
        let blocks = BlockCatalog::from_palette(&tables::load_block_palette(install)?)?
            .with_items(&items)?
            .with_plants(&plants, &items)?
            .with_bodies(pools, &items)?;
        let objects = ObjectCatalog::from_items(&items, &blocks, |path| {
            install.entry(&format!("prefabs/{path}.binfab")).is_some()
        });
        let catalog = ItemCatalog::load(install)?.items.into_iter();
        let catalog =
            ItemCatalog::from_items(catalog.chain(crate::gear::generated_rings()).collect());
        // LibreTRV's own items over their prefabs (data/custom_items.yaml).
        let catalog = crate::custom_items::CustomItems::builtin().apply(catalog);
        // The items used the moment they reach a player (data/used_on_grant.yaml).
        let catalog = crate::used_on_grant::UsedOnGrant::builtin().apply(catalog);
        let pools = AppearancePools::load(install)?;
        let (styles, style_groups) = styles_by_item_type(&pools);
        let looks = pools
            .pools
            .iter()
            .flat_map(|pool| pool.appearances().map(|look| &look.name_key));
        let tower = [
            crate::tower::NO_FLUX,
            crate::tower::NO_FLOOR,
            crate::locks::EARNED,
            CHALLENGE_REWARD,
        ];
        let tower = tower.into_iter().chain(crate::tower::DIFFICULTIES);
        let tower: Vec<String> = tower.map(str::to_owned).collect();
        let challenges = Challenges::load(install)?;
        let tiers = challenges
            .list
            .iter()
            .flat_map(|challenge| &challenge.levels);
        let mut names: BTreeMap<String, String> = catalog
            .items
            .iter()
            .map(|item| &item.name_key)
            .chain(looks)
            .chain(&tower)
            .chain(tiers.map(|level| &level.name))
            .filter_map(|key| Some((key.clone(), language.get(key)?.to_owned())))
            .chain(crate::custom_items::CustomItems::builtin().english_names(&catalog))
            .collect();
        let shown = Shown::load(install, &language)?;
        let gem_tiers = GemTiers::load(install)?;
        let (gem_dusts, gem_insurance) = (GemDusts::load(install)?, GemInsurance::load(install)?);
        let gem_slots = GemSlots::load(install)?;
        let class_gear = tables::load_class_gear(install)?;
        let power_ranks = PowerRankTable::load(install)?;
        let mastery = MasteryTable::load(install)?;
        let data = Arc::clone(crate::data::Data::builtin());
        let recipes = RecipeBook::load(install)?;
        let progression = ProgressionSystems::load(install)?;
        let claims = Claims::load(install)?;
        let roots = world_prefabs(&data, &catalog, &recipes, &progression, &fishing);
        let forms = crate::conveyance_forms::ConveyanceForms::builtin();
        let roots = roots
            .into_iter()
            .chain(paragon_prefabs(&class_gear, &claims, &catalog))
            .chain(effects)
            .chain(forms.roots());
        let (mut abilities, mut prefabs) = AbilityUses::load(install, &catalog, roots)?;
        forms.apply(&mut abilities, &mut prefabs);
        forms.hide_banners(install, &mut prefabs);
        crate::flask::use_cooldowns(&mut abilities, &data.tuning().flask.use_cooldowns)?;
        // What a wear leaves off of a flask the engine runs by its use alone
        // (`Instance::put_on_worn`).
        let partly = |item: &&AbilityUse| {
            abilities.drinkable(&item.path) && !abilities.engine_ready(&item.path)
        };
        for item in abilities.iter().filter(partly) {
            let worn = item
                .worn_effects()
                .into_iter()
                .flat_map(|worn| &worn.effects);
            for effect in worn.filter(|e| !Readiness::of_chain(e, &prefabs).chain_ready()) {
                let item = item.path.as_str();
                tracing::debug!(item, %effect, "a flask's worn effect the engine does not run; left off");
            }
        }
        // What a 0x2A6's draw leaves out (`effects::listener`).
        for pool in prefabs.iter() {
            let drawn = pool.drawn_apart().iter().map(|(entry, _)| entry);
            let unrun = |e: &&String| {
                prefabs.get(e).is_some() && !Readiness::of_chain(e, &prefabs).chain_ready()
            };
            for entry in drawn.filter(unrun) {
                let pool = pool.path.as_str();
                tracing::debug!(pool, %entry, "a random listener's entry the engine does not run; left out of its draw");
            }
        }
        let converted = crate::geode::behaviours::converted_blocks(install, &prefabs, &items);
        let converted = converted
            .iter()
            .map(|(path, body)| (path.as_str(), &body[..]));
        let blocks = blocks.with_bodies(converted, &items)?;
        let attacks = BlockAttacks::of(&prefabs, abilities.bar());
        let tower = crate::tower::TowerData::builtin();
        let titans: Vec<&str> = tower.floors.iter().map(|f| f.titan.as_str()).collect();
        // And the mobs their chains bear, which swing and play by their brains, the players'
        // turrets that throw their own, and the roster's mobs and the delves' path creatures and
        // bosses, which swing by their files (`crate::delves::births`).
        let borne = prefabs.reach_mob(titans.iter().copied()).borne.into_iter();
        let turrets = (prefabs.iter()).filter(|p| prefabs.turret_throw(p).is_some());
        let roster = data.roster().map(|(_, mob)| mob.prefab.as_str());
        let delve = crate::delves::DelveData::builtin().plan.prefabs();
        let swung: Vec<&str> = (titans.iter().copied())
            .chain(borne.chain(turrets).map(|creature| creature.path.as_str()))
            .chain(roster)
            .chain(delve.iter().map(String::as_str))
            .collect();
        let swings = CreatureSwings::load(install, &abilities, &prefabs, &swung);
        let channels = ClassChannels::load(install, &abilities, &prefabs)?;
        let keys = CreatureKeys::load(install, &prefabs, &abilities, &swung);
        let shots = CreatureShots::load(install, &prefabs);
        let mob_kinds =
            crate::mobs::MobKind::all(&data, &prefabs, &attacks, &swings, &keys, &shots);
        // The names a dungeon quest may give a roster mob that the language holds: its prefab's
        // file's key and its brain's ([`WorldContent::mob_name`]).
        let mob_names = data.roster().flat_map(|(id, mob)| {
            let brain = mob_kinds.get(&id).and_then(|kind| kind.prefab.name.clone());
            [Some(file_name_key(&mob.prefab)), brain]
                .into_iter()
                .flatten()
        });
        names.extend(mob_names.filter_map(|key| {
            let text = language.get(&key)?.to_owned();
            Some((key, text))
        }));
        for (&id, _) in mob_kinds.iter().filter(|(_, kind)| kind.falls_back()) {
            let mob = data.mob(id).name.as_str();
            tracing::warn!(
                mob,
                "a roster mob's move the engine does not run: trvd lands it, or fires its projectile"
            );
        }
        let mut throw_points = ThrowPoints::load(install)?;
        forms.throw_points(install, &prefabs, &mut throw_points);
        let tables = install.entries("prefabs/collections/collection_*.binfab")?;
        let collections = install.scan(tables).map(|(entry, data)| {
            let kind = entry.name().trim_start_matches("collection_");
            let kind = kind.trim_end_matches(".binfab").to_owned();
            Ok((kind, tables::collection_groups(&data?)))
        });
        let collections = collections.collect::<Result<_, WorldError>>()?;
        let stations = StationBook::load(install)?;
        let portals = PortalBook::load(install)?;
        let upgrades = ItemUpgrades::load(install)?;
        let upgrade_trees = UpgradeTrees::load(install)?;
        let deconstruct = DeconstructBook::load(install)?;
        let lootboxes = LootboxBook::load(&catalog, &gem_tiers, LootboxData::builtin());
        let auras = AuraBook::load(install);
        let professions = Professions::load(install)?;
        let star_bar = StarBarTiers::load(install)?;
        let floor_sets = FloorSets::load(install)?;
        let shot_keys = ShotKeys::load(install, &abilities);
        let move_keys = MoveKeys::load(install, &prefabs, &abilities);
        let (weapon_auras, hat_auras) = auras.counts();
        tracing::info!(
            palette = blocks.palette_len(),
            blocks = blocks.len(),
            placeable_items = items.len(),
            object_items = objects.len(),
            classes = classes.len(),
            items = catalog.len(),
            gem_tiers = gem_tiers.len(),
            power_ranks = power_ranks.len(),
            abilities = abilities.len(),
            prefabs = prefabs.len(),
            prefabs_missing = prefabs.missing().count() + abilities.missing().count(),
            prefabs_unreadable = prefabs.unreadable().count(),
            abilities_engine_ready = abilities.engine_ready_count(),
            mob_kinds = mob_kinds.len(),
            recipes = recipes.len(),
            default_recipes = recipes.defaults().len(),
            stations = stations.len(),
            portals = portals.len(),
            weapon_auras,
            hat_auras,
            claims = claims.len(),
            "world content loaded from the install"
        );
        let mut content = Self {
            blocks,
            classes,
            objects,
            items: Arc::new(catalog),
            gem_tiers,
            gem_dusts,
            gem_insurance,
            gem_slots,
            class_gear,
            power_ranks,
            mastery,
            multipliers: Multipliers::load(install)?,
            geode_mastery: MasteryTable::load_geode(install)?,
            geode_multipliers: Multipliers::load_geode(install)?,
            pvp_mastery: MasteryTable::load_pvp(install)?,
            styles,
            style_groups,
            names,
            mob_kinds,
            abilities,
            prefabs,
            attacks,
            throw_points,
            shots,
            swings,
            channels,
            keys,
            shot_keys,
            move_keys,
            data,
            recipes,
            collections,
            stations,
            portals,
            upgrades,
            upgrade_trees,
            companions: crate::geode::companion::read_content(install),
            deconstruct,
            auras,
            professions,
            claims,
            star_bar,
            stat_ranges: StatRanges::load(install)?,
            daily_bonus: DailyBonuses::load(install)?,
            club_levels: libretrv_content::tables::ClubLevels::load(install)?,
            challenges,
            new_player: LoginSchedule::load(install)?,
            floor_sets,
            vault_keys: Vec::new(),
            lootboxes,
            shown,
            loot_tags: LootTags::builtin().clone(),
            fuels: FuelDefs::load(install)?,
            plants,
            fishing,
            badges: BadgeTable::default(),
            leaderboards: LeaderboardTable::load(install)?,
            progression,
            auction: Auction::load(install)?,
            trading: TradingData::builtin().clone(),
            trade_post_mastery: crate::trade::post_mastery(&tables::interaction_requirements(
                install,
                crate::trade::TRADING_POST,
            )?),
            activities: Arc::new(
                crate::golden_thread::ThreadData::builtin()
                    .with_made_threads(Activities::load(install)?),
            ),
            npc_brains: Arc::new(NpcBrains::load(install)?),
            npc_stores: Arc::new(NpcStores::load(install)?),
            forms: forms.clone(),
            visibility: Arc::new(VisibilityGates::load(install)?),
            welcome_crates: crate::welcome_back::crate_pools(install, WelcomeBack::builtin())?,
            tools: crate::geode::tools::read_tools(install),
            thruster: crate::geode::ncharge::read_thruster(install),
            omni: crate::geode::gather::read_omni(install),
            timed_unlockers: crate::geode::timed_loot::read_unlockers(install),
            suit: crate::geode::loadout::read_suit(install),
        };
        content.badges = BadgeTable::load(install, &content.items)?;
        for (group, rank, id) in content.badges.unknown_rewards() {
            tracing::info!(
                group,
                rank,
                id,
                "a badge tier names a reward no reward defines"
            );
        }
        for name in content.data.fishing().unknown_in(&content.fishing) {
            tracing::warn!(
                name,
                "a name of data/fishing.yaml the install's fishing tables lack"
            );
        }
        for (item, lacked) in crate::lootbox::unborn_pinatas(&content) {
            tracing::warn!(
                item,
                ?lacked,
                "a piñata of data/lootboxes.yaml the world does not bear: its throw is cancelled"
            );
        }
        content.vault_keys = crate::locks::keys(&content);
        // The least of every chest's.
        let chest_health = CHESTS.map(|class| content.chest_health(class));
        let chest_health = chest_health.into_iter().min().unwrap_or(0);
        let chest_slots = content.chest_slots();
        if chest_health == 0 || chest_slots == 0 {
            tracing::warn!(
                chest_health,
                chest_slots,
                "a chest's prefab is not in the install: a dungeon chest of no health has no \
                 vitals and no hit breaks it, a community chest of no slots holds nothing"
            );
        }
        for tag in content.unserved_mob_drops() {
            tracing::warn!(
                tag,
                "a mob drop row of data/loot_tags.yaml no served mob carries"
            );
        }
        Ok(content)
    }

    /// The tags of [`MOB_DROPS`] that no roster mob's prefab carries, whose rows give nothing.
    #[must_use]
    pub fn unserved_mob_drops(&self) -> Vec<&'static str> {
        let roster = self.data.roster();
        let prefabs = roster.filter_map(|(_, mob)| self.prefabs.get(&mob.prefab));
        let carried: BTreeSet<String> = prefabs
            .flat_map(|prefab| prefab.tags.iter().map(|tag| tag.to_ascii_lowercase()))
            .collect();
        let unserved = MOB_DROPS.into_iter().filter(|tag| !carried.contains(*tag));
        unserved.collect()
    }
}

/// The system line of an hourly challenge's tier paid, {0} the reward's name, {1} its count and
/// {2} the challenge's (FACT, the language's text, which neither the exe nor the HUD's SWFs
/// name; INFERRED that the server sends it). Its text is in [`WorldContent::names`], with each
/// challenge tier's name.
pub const CHALLENGE_REWARD: &str = "$ChallengeRewardFormat";

/// The tags whose data/loot_tags.yaml rows are a mob's own drops, Glim, the families' materials,
/// the Radiant Giant's and the gem worlds' mana mobs', checked against the served mobs at load.
pub const MOB_DROPS: [&str; 12] = [
    "commondrop_npc",
    "mushroomman",
    "skeleton",
    "bug",
    "robot",
    "candynpc",
    "fae",
    "radiantgiant",
    "radiantgianttrophy",
    "moray_mana_water_trophy",
    "diatryma_mana_air_trophy",
    "beeniebot_mana_trophy",
];

/// The texts and images a store product may show (trvd's store): every key of the language
/// table (a product names its own `$StoreProduct_` keys, an item's, a collectable's or a
/// costume's, as the Cranny's costumes name `$prefabs_skins_`), and the install's paths under
/// `ui/`, each in small letters, as both are looked up with case ignored.
#[derive(Clone, Debug, Default)]
pub struct Shown {
    texts: BTreeSet<String>,
    images: BTreeSet<String>,
}

impl Shown {
    /// Reads them from `install` and its language table `language`.
    ///
    /// # Errors
    ///
    /// [`WorldError`] when the install's listing fails.
    pub fn load(install: &Install, language: &LanguageTable) -> Result<Self, WorldError> {
        let images = install.entries("ui/**")?;
        Ok(Self {
            texts: (language.iter())
                .map(|(key, _)| key.to_ascii_lowercase())
                .collect(),
            images: images
                .map(|entry| entry.path().to_ascii_lowercase())
                .collect(),
        })
    }

    /// Whether none were read, when the store checks no text or image.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.texts.is_empty() && self.images.is_empty()
    }

    /// Whether the language table holds `key`.
    #[must_use]
    pub fn text(&self, key: &str) -> bool {
        self.texts.contains(&key.to_ascii_lowercase())
    }

    /// Whether the install holds the image `path`.
    #[must_use]
    pub fn image(&self, path: &str) -> bool {
        self.images.contains(&path.to_ascii_lowercase())
    }
}

/// `prefab`'s MaxHealth (0x0E stat 2) as whole hits, clamped to 0 to 255 and cut; 0 without it:
/// a dungeon chest's ([`WorldContent::chest_health`], its vitals).
pub(crate) fn whole_hits(prefab: Option<&tables::Prefab>) -> u8 {
    let most = prefab.and_then(tables::Prefab::max_health).unwrap_or(0.0);
    most.clamp(0.0, f32::from(u8::MAX)) as u8
}

/// The language key of a creature's prefab's file `prefab` (`npc/fae_darkfae_king_boss`):
/// `$fae_darkfae_king_boss`.
fn file_name_key(prefab: &str) -> String {
    format!("${}", prefab.rsplit('/').next().unwrap_or(prefab))
}

/// The classes of biomes.yaml's `props.chests` rows, each one prefab for every biome.
const CHESTS: [KitClass; 3] = [KitClass::Lair, KitClass::Recipe, KitClass::Large];

/// The chest of a dungeon of `class`, of any biome.
fn chest(class: KitClass) -> crate::dungeon_runs::Prop {
    crate::dungeon_runs::Prop::Chest(crate::worlds::Biome::Sea, class)
}

/// The prefabs the world names beside the abilities': the roster's mobs, the Good Karma NPCs,
/// the dungeon props, the Shadow Tower vaults' and the Everdark Vault's loot items, the Shadow
/// Colosseum's invasion explosion, the community chests, the allies of
/// the item catalog and the entities its items' uses spawn (the ring boxes', [`crate::lootbox::RingRule`]), the
/// effects a jump and a placed block put on a player, the recipes' completion effects, on the
/// crafter and on the station ([`crate::crafting`]), the Gearcrafter's Vault's splitters, the piñatas the
/// auto-use items' picks birth ([`crate::adventures::Bonus::spawns`]), the club fixtures' worn
/// effects ([`crate::club_fixtures::FixtureDef::effects`]), the effects the
/// progression systems' upgrades put on ([`crate::progression`]), every item's use effects
/// ([`crate::lootbox::donated`], [`crate::used_on_grant`]) and each fishing pole's cast: its projectile,
/// explosion and bobber, which the world spawns itself ([`crate::fishing`]).
fn world_prefabs(
    data: &crate::data::Data,
    catalog: &ItemCatalog,
    recipes: &RecipeBook,
    progression: &ProgressionSystems,
    fishing: &FishingBook,
) -> Vec<String> {
    use crate::dungeon_runs::Prop;
    let props = CHESTS.map(chest).into_iter().chain([
        Prop::Completion,
        Prop::Outside,
        Prop::Teleporter,
        Prop::ShadowChest,
        Prop::QuestChest,
        Prop::Skulls,
        Prop::Vault,
        Prop::InvasionVault,
        Prop::Offer,
    ]);
    let floors = crate::tower::TowerData::builtin().floors.iter();
    let colosseum = crate::worlds::adventure2::colosseum().into_iter();
    // The piñatas the auto-use items' picks birth (`crate::adventures::Bonus::spawns`).
    let picks = &crate::adventures::AdventuresData::builtin().bonus;
    data.roster()
        .map(|(_, mob)| mob.prefab.clone())
        .chain(data.good_karma().iter().map(|npc| npc.prefab.clone()))
        .chain(props.map(|prop| data.prop_prefab(prop).to_owned()))
        .chain(data.own_chests().iter().cloned())
        .chain(floors.flat_map(|floor| floor.loot.clone()))
        .chain(colosseum.flat_map(|colosseum| {
            let loot = colosseum.lock.iter().map(|key| key.loot.clone());
            loot.chain([colosseum.explosion.clone()])
        }))
        .chain(crate::chests::COMMUNITY_CHESTS.map(str::to_owned))
        .chain(crate::chests::CLUB_CHESTS.map(str::to_owned))
        .chain(
            catalog
                .items
                .iter()
                .filter_map(|item| item.ally_npc.clone()),
        )
        .chain(catalog.items.iter().flat_map(|item| item.spawns.clone()))
        // What a conveyance's rider holds (`Registry::ride_abilities`): the Uplands' glide
        // reduction immunity of some mounts and wings lies outside the abilities' folder.
        .chain((catalog.items.iter()).flat_map(|item| item.riding_abilities.clone()))
        // What every player in an official zone wears (`crate::zone_effects`).
        .chain(crate::worlds::official::AdventureWorlds::builtin().player_effects())
        // A returning player's effect, its companion and its crates' pools.
        .chain(WelcomeBack::builtin().prefabs())
        .chain(data.player_jump_effects().iter().cloned())
        // The reviver, whose 0x182 times the revive (`crate::revive`).
        .chain([crate::REVIVER.to_owned()])
        // The delves' path creatures and bosses (`crate::delves::births`).
        .chain(crate::delves::DelveData::builtin().plan.prefabs())
        // Every prefab a delve stands a device or a prop as: their kinds, sizes, models and
        // signs (`crate::delves::devices`, the deltaliths' `crate::delves::mods`).
        .chain(crate::delves::DelveData::builtin().device_prefabs())
        // The delve coins' powerup (`crate::delves::coins`).
        .chain(crate::delves::DelveData::builtin().coins.prefabs())
        // The cave creatures the spawners bear, with their chains (`crate::geode::spawners`).
        .chain(crate::geode::spawners::creature_prefabs())
        // The harvest layers' live entities, with their chains (`crate::live_plants`).
        .chain(crate::adventure::harvest::HarvestTable::builtin().live_prefabs())
        .chain(data.player_place_effects().iter().cloned())
        .chain(recipes.iter().flat_map(|recipe| recipe.completion.clone()))
        .chain((recipes.iter()).flat_map(|recipe| recipe.station_completion.clone()))
        .chain(crate::gearcraft::splitters())
        .chain(picks.values().filter_map(|pick| pick.spawns.clone()))
        .chain(
            crate::club_fixtures::data()
                .effect_paths()
                .map(str::to_owned),
        )
        .chain(progression.effect_paths().into_iter().map(str::to_owned))
        // Every item's use effects: a drop's gives what it names (`crate::lootbox::donation`), an
        // item used on grant puts on the rest (`crate::used_on_grant`).
        .chain((catalog.items.iter()).flat_map(|item| item.use_effects.clone()))
        .chain(fishing.poles.values().flat_map(|pole| {
            [&pole.projectile, &pole.explosion, &pole.bobber]
                .into_iter()
                .filter(|path| !path.is_empty())
                .cloned()
        }))
        .collect()
}

/// The use effects of the items the classes' Paragon claims give (`ClassGear::paragon`), which a
/// Paragon level gives as what they give (the world host's `paragon`).
fn paragon_prefabs<'a>(
    class_gear: &'a BTreeMap<String, ClassGear>,
    claims: &'a Claims,
    catalog: &'a ItemCatalog,
) -> impl Iterator<Item = String> + 'a {
    let rewards = class_gear.values().map(|gear| &gear.paragon);
    let keys = rewards.flat_map(|paragon| {
        let levels = paragon.levels.values().flatten();
        levels.chain(&paragon.every).chain(&paragon.prime)
    });
    let items = keys
        .filter_map(|key| claims.get(key))
        .flat_map(|claim| &claim.items);
    let used = items.filter_map(|(item, _)| catalog.get(item));
    used.flat_map(|def| def.use_effects.iter().cloned())
}

/// The styles of `pools` by the item type each pool is of, its file named after the type's
/// `KItemType` name (`hat`, `weapon_staff`), each appearance's type the item type's where it names
/// none, the appearance type of the same name (FACT, `FUN_1407d4990`): every style of a type in
/// its pool's order, and the same by group.
#[allow(clippy::type_complexity)] // the two fields' own types
fn styles_by_item_type(
    pools: &AppearancePools,
) -> (
    BTreeMap<i64, Vec<Appearance>>,
    BTreeMap<i64, BTreeMap<String, Vec<Appearance>>>,
) {
    let named = |all: &[(i64, &str)], name: &str| {
        let mut all = all.iter();
        all.find(|(_, own)| own.eq_ignore_ascii_case(name))
            .map(|(value, _)| *value)
    };
    let (mut styles, mut grouped) = (BTreeMap::new(), BTreeMap::new());
    for pool in &pools.pools {
        let Some(kind) = named(item_type::ALL, &pool.name) else {
            continue;
        };
        let own = item_type::name(kind).and_then(|name| named(appearance_type::ALL, name));
        let mut all = Vec::new();
        let groups: &mut BTreeMap<String, Vec<Appearance>> = grouped.entry(kind).or_default();
        for group in &pool.groups {
            let looks = group.appearances.iter().cloned().map(|mut look| {
                if look.appearance_type == appearance_type::NONE {
                    look.appearance_type = own.unwrap_or(appearance_type::NONE);
                }
                look
            });
            let looks: Vec<Appearance> = looks.collect();
            all.extend(looks.iter().cloned());
            groups.entry(group.name.clone()).or_default().extend(looks);
        }
        styles.insert(kind, all);
    }
    (styles, grouped)
}

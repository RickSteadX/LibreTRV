//! The exe's enums that items, equipment and recipes hold, as named constants: `KItemType`,
//! `KItemRarity`, the appearance types, `KCollectionType`, the Marketplace's `KItemCategory`, the
//! equipment slot types, the recipes' item types and count increases, the professions, the forges'
//! upgrade enums and the lockboxes' rule types.
//!
//! FACT: each is a reflected table of the 103-457 exe, entries of `{name pointer, value, 0}` ending
//! in `None` = −1 (docs/research/gear-items.md section 2.2; docs/research/s7-action-content.md
//! section 13 says how to read such a table). The constants are in value order; a value no entry
//! names has none (item types 0 to 3, 7, 10 and 11). The power rank keys are
//! [`super::power_rank_key`].

/// One enum module: a constant per value, `ALL` and `name`.
macro_rules! exe_enum {
    ($(#[$meta:meta])* $module:ident { $($name:ident = $value:literal $text:literal,)* }) => {
        $(#[$meta])*
        pub mod $module {
            $(
                #[doc = concat!("`", $text, "`.")]
                pub const $name: i64 = $value;
            )*
            /// Every value with the exe's name for it, in value order.
            pub const ALL: &[(i64, &str)] = &[$(($value, $text)),*];
            /// The exe's name for `value`.
            #[must_use]
            pub fn name(value: i64) -> Option<&'static str> {
                ALL.iter().find(|(v, _)| *v == value).map(|(_, name)| *name)
            }
        }
    };
}

exe_enum! {
    /// `KItemType`, an item's 0x62 field 10 (FACT, the table at `0x1413526B0`, whose first entry
    /// names −1 `Invalid`).
    item_type {
        NONE = -1 "None",
        WEAPON_PISTOL = 4 "Weapon_Pistol",
        WEAPON_BOW = 5 "Weapon_Bow",
        WEAPON_STAFF = 6 "Weapon_Staff",
        WEAPON_SPEAR = 8 "Weapon_Spear",
        WEAPON_FIST = 9 "Weapon_Fist",
        HAT = 12 "Hat",
        FACE = 13 "Face",
        WEAPON_MELEE = 14 "Weapon_Melee",
        RING_MAX_HEALTH = 15 "Ring_MaxHealth",
        RING_LASERMANCY = 16 "Ring_Lasermancy",
        RING_PHYSICAL_DAMAGE = 17 "Ring_PhysicalDamage",
        RING_MAGIC_DAMAGE = 18 "Ring_MagicDamage",
        FISH = 19 "Fish",
        PVP_BANNER = 20 "PVPBanner",
        GEM = 21 "Gem",
        GEODE_COMPANION = 22 "GeodeCompanion",
        MODULE = 23 "Module",
        RELIQUARY = 24 "Reliquary",
        DRAGON_FRAGMENT = 25 "DragonFragment",
        COMPOSTABLE = 26 "Compostable",
        FOOD = 27 "Food",
        COMPANION_EGG = 28 "CompanionEgg",
        DECON_BOX = 29 "DeconBox",
        MEMENTO = 30 "Memento",
    }
}

exe_enum! {
    /// `KItemRarity`, an item's 0x62 field 9 and field 17 (FACT, the table at `0x1413543D0`).
    item_rarity {
        NONE = -1 "None",
        COMMON = 0 "Common",
        UNCOMMON = 1 "Uncommon",
        RARE = 2 "Rare",
        EPIC = 3 "Epic",
        LEGENDARY = 4 "Legendary",
        RELIC = 5 "Relic",
        RESPLENDENT = 6 "Resplendent",
        SHADOW1 = 7 "Shadow1",
        SHADOW2 = 8 "Shadow2",
        SHADOW3 = 9 "Shadow3",
        SHADOW4 = 10 "Shadow4",
        SHADOW5 = 11 "Shadow5",
        RADIANT1 = 12 "Radiant1",
        STELLAR1 = 13 "Stellar1",
        RADIANT2 = 14 "Radiant2",
        STELLAR2 = 15 "Stellar2",
        RADIANT3 = 16 "Radiant3",
        STELLAR3 = 17 "Stellar3",
        RADIANT4 = 18 "Radiant4",
        STELLAR4 = 19 "Stellar4",
        RADIANT5 = 20 "Radiant5",
        STELLAR5 = 21 "Stellar5",
        CRYSTAL1 = 22 "Crystal1",
        CRYSTAL2 = 23 "Crystal2",
        CRYSTAL3 = 24 "Crystal3",
        CRYSTAL4 = 25 "Crystal4",
        CRYSTAL5 = 26 "Crystal5",
        MYSTIC1 = 27 "Mystic1",
        MYSTIC2 = 28 "Mystic2",
        MYSTIC3 = 29 "Mystic3",
        MYSTIC4 = 30 "Mystic4",
        MYSTIC5 = 31 "Mystic5",
    }
}

exe_enum! {
    /// The appearance types, an appearance's field 3 (0x1BA field 0, the loot pools; FACT, the
    /// table at `0x14135CB90`, whose first entry names −1 `Invalid`).
    appearance_type {
        NONE = -1 "None",
        FACE = 0 "Face",
        HAT = 1 "Hat",
        HELMET = 2 "Helmet",
        WEAPON_MELEE = 3 "Weapon_Melee",
        WEAPON_PISTOL = 4 "Weapon_Pistol",
        WEAPON_STAFF = 5 "Weapon_Staff",
        WEAPON_BOW = 6 "Weapon_Bow",
        WEAPON_SPEAR = 7 "Weapon_Spear",
        WEAPON_FIST = 8 "Weapon_Fist",
        PVP_BANNER = 9 "PVPBanner",
        RING_MAX_HEALTH = 10 "Ring_MaxHealth",
        RING_LASERMANCY = 11 "Ring_Lasermancy",
        RING_PHYSICAL_DAMAGE = 12 "Ring_PhysicalDamage",
        RING_MAGIC_DAMAGE = 13 "Ring_MagicDamage",
    }
}

exe_enum! {
    /// `KCollectionType`, the kinds of the collections 0x1BC (FACT, the table at `0x14134E7C0`).
    collection_type {
        NONE = -1 "None",
        EQUIPMENT_APPEARANCE = 0 "EquipmentAppearance",
        RECIPE = 1 "Recipe",
        MOUNT = 2 "Mount",
        PET = 3 "Pet",
        SKIN = 4 "Skin",
        CART = 5 "Cart",
        FLASK = 6 "Flask",
        WINGS = 7 "Wings",
        TOME = 8 "Tome",
        BOAT = 9 "Boat",
        SAIL = 10 "Sail",
        FISHING_POLE = 11 "FishingPole",
        FISH = 12 "Fish",
        FLASK_EFFECT = 13 "FlaskEffect",
        BADGE = 14 "Badge",
        AURA = 15 "Aura",
        GEODE_COMPANION = 16 "GeodeCompanion",
        SECONDARY_SKIN = 17 "SecondarySkin",
        MEMENTO = 18 "Memento",
    }
}

exe_enum! {
    /// `KItemCategory`, the Marketplace's item types of `prefabs/auction/category` field 1 (FACT,
    /// the table at `0x14134E9A0`), each the name of an item's 0x62 field 2 display
    /// category and of a `$AuctionItemCategory_*` text.
    item_category {
        CRAFTING = 0 "Crafting",
        ITEMS = 1 "Items",
        BUILDING = 2 "Building",
        DECORATION = 3 "Decoration",
        BLOCKS = 4 "Blocks",
    }
}

exe_enum! {
    /// The equipment slot types, an item's 0x82 field 0 and the index of 0x84 field 0 (FACT, the
    /// table at `0x141351520`, whose first entry names −1 `Invalid`;
    /// docs/research/protocol-map/player-build.md section 2.3). Equipment labels the modifiers of
    /// an equipped item with its slot type's name (docs/research/gear-items.md section 7.2).
    slot_type {
        NONE = -1 "None",
        WEAPON = 0 "Weapon",
        PRIMARY_ABILITY = 1 "PrimaryAbility",
        ABILITY1 = 2 "Ability1",
        ABILITY2 = 3 "Ability2",
        HAT = 4 "Hat",
        FACE = 5 "Face",
        RING = 6 "Ring",
        FLASK = 7 "Flask",
        TOME = 8 "Tome",
        PLACEABLE = 9 "Placeable",
        BLOCK_DESTROYER = 10 "BlockDestroyer",
        PET = 11 "Pet",
        MOUNT = 12 "Mount",
        WINGS = 13 "Wings",
        BOAT = 14 "Boat",
        PASSIVE_ABILITY = 15 "PassiveAbility",
        HOMEWORLD = 16 "Homeworld",
        BASIC_ABILITY = 17 "BasicAbility",
        ABILITY_SWAP1 = 18 "AbilitySwap1",
        ABILITY_SWAP2 = 19 "AbilitySwap2",
        DODGE = 20 "Dodge",
        REVIVER = 21 "Reviver",
        CART = 22 "Cart",
        ABILITY_SWAP3 = 23 "AbilitySwap3",
        FUEL_DEPENDENT = 24 "FuelDependent",
        FRIEND_FINDER = 25 "FriendFinder",
        SAIL = 26 "Sail",
        FISHING_POLE = 27 "FishingPole",
        FAMILIAR = 28 "Familiar",
        MOUNT_BASIC_ABILITY = 29 "MountBasicAbility",
        FLASK_EFFECT1 = 30 "FlaskEffect1",
        FLASK_EFFECT2 = 31 "FlaskEffect2",
        PVP_CONSUMABLE = 32 "PVPConsumable",
        PVP_BANNER = 33 "PVPBanner",
        SUBCLASS_PASSIVE_ABILITY = 34 "SubclassPassiveAbility",
        MOUNT_PRIMARY_ABILITY = 35 "MountPrimaryAbility",
        MOUNT_ABILITY1 = 36 "MountAbility1",
        MOUNT_ABILITY2 = 37 "MountAbility2",
        MOUNT_DODGE = 38 "MountDodge",
        ABILITY_SWAP4 = 39 "AbilitySwap4",
        JUMP = 40 "Jump",
        MODULE_BASIC_ABILITY = 41 "ModuleBasicAbility",
        MODULE_PRIMARY_ABILITY = 42 "ModulePrimaryAbility",
        MODULE_ABILITY1 = 43 "ModuleAbility1",
        MODULE_ABILITY2 = 44 "ModuleAbility2",
        MODULE_BATTERY = 45 "ModuleBattery",
        MODULE_COMPANION = 46 "ModuleCompanion",
        MODULE_ENERGY = 47 "ModuleEnergy",
        MODULE_RELIQUARY = 48 "ModuleReliquary",
        MODULE_RELIQUARY2 = 49 "ModuleReliquary2",
        EDIBLE = 50 "Edible",
        ABILITY_SWAP5 = 51 "AbilitySwap5",
        ABILITY_SWAP6 = 52 "AbilitySwap6",
    }
}

exe_enum! {
    /// `KRecipeItemType`, a recipe item's field 4 (FACT, the table at `0x141361760`).
    recipe_item_type {
        PREFAB = 0 "Prefab",
        CLAIM = 1 "Claim",
        COLLECTABLE = 2 "Collectable",
        TITLE = 3 "Title",
    }
}

exe_enum! {
    /// `KRepeatIncreaseType`, a recipe item's field 7: how its count grows with the crafts counted
    /// (FACT, the table at `0x1413617e0`).
    repeat_increase_type {
        NONE = 0 "None",
        SUM = 1 "Sum",
        SUBSTRACT = 2 "Substract",
        MULTIPLY = 3 "Multiply",
    }
}

exe_enum! {
    /// `KProfession`, a crafting station's 0x98 field 2 and the index of the crafting component's
    /// field 13 (FACT, the table at `0x14135b530`); each loads from `prefabs/professions/{name}`.
    profession {
        NONE = -1 "None",
        GARDENING = 0 "Gardening",
        RINGCRAFTING = 1 "Ringcrafting",
        RUNECRAFTING = 2 "Runecrafting",
        CRYSTALLOGY = 3 "Crystallogy",
        MYSTICISM = 4 "Mysticism",
        MARTIAL_ARTS = 5 "MartialArts",
        GEARCRAFTING = 6 "Gearcrafting",
    }
}

exe_enum! {
    /// `KItemUpgradeType`, what an upgrade does: `UpgradeItem`'s third int and the index of an
    /// upgrade station's 0x124 field 1 (FACT, the table at `0x141358970`).
    upgrade_type {
        ADD_STAT = 0 "AddStat",
        ADD_QUALITY = 1 "AddQuality",
        REDUCE_MINIMUM_LEVEL = 2 "ReduceMinimumLevel",
        INCREASE_RARITY = 3 "IncreaseRarity",
        PICK_NEW_STATS = 4 "PickNewStats",
        ADD_STAT_BONUS = 5 "AddStatBonus",
        PICK_NEW_PARTICLES = 6 "PickNewParticles",
        ADD_GEM_QUALITY = 7 "AddGemQuality",
        REPAIR_GEM = 8 "RepairGem",
        ADD_GEM_STAT_BONUS = 9 "AddGemStatBonus",
        RESELECT_GEM_STATS = 10 "ReselectGemStats",
        MOVE_GEM_UPGRADE = 11 "MoveGemUpgrade",
        UPGRADE_TREE_BONUS = 12 "UpgradeTreeBonus",
        UPGRADE_GEM_TIER = 13 "UpgradeGemTier",
    }
}

exe_enum! {
    /// `KItemUpgradeStation`, an upgrade station's 0x124 field 0, which names the window the
    /// client opens at it (FACT, the table at `0x141352c00`; `FUN_140252690`).
    upgrade_station {
        FORGE = 0 "Forge",
        CHAOS_FORGE = 1 "ChaosForge",
        DECONSTRUCTOR = 2 "Deconstructor",
        ADVANCED_FORGE = 3 "AdvancedForge",
        GEM_FORGE = 4 "GemForge",
        COMPANION_FORGE = 5 "CompanionForge",
        MODULE_UPGRADER = 6 "ModuleUpgrader",
        FOREVER_HOME_FINDER = 7 "ForeverHomeFinder",
        COMPOST_DECONSTRUCTOR = 8 "CompostDeconstructor",
        ANY_DECONSTRUCTOR = 9 "AnyDeconstructor",
        UPGRADE_TREE = 10 "UpgradeTree",
    }
}

exe_enum! {
    /// `KGemUpgradeResult`, the int of a gem's `OnUpgradeFinished` (FACT, the table at
    /// `0x141357540`).
    gem_upgrade_result {
        GREAT_FAILURE = 0 "GreatFailure",
        GREAT_SUCCESS = 1 "GreatSuccess",
        SUCCESS = 2 "Success",
        FAILURE = 3 "Failure",
        REPAIRED = 4 "Repaired",
    }
}

exe_enum! {
    /// `KGemLevelRewardType`, what a gem tier's level record gives at that level (FACT, the table
    /// at `0x14135d1e0`; `super::GemLevel`).
    gem_level_reward {
        ADD_STAT = 0 "AddStat",
        UPGRADE_STAT = 1 "UpgradeStat",
        ADD_STAT_AND_UPGRADE = 2 "AddStatAndUpgrade",
        UPGRADE_ALL_STATS = 3 "UpgradeAllStats",
        UPGRADE_SET_BONUSES = 4 "UpgradeSetBonuses",
    }
}

exe_enum! {
    /// `KUpgradeType`, whether a gem level costs dust, amber or both (FACT, the table at
    /// `0x14135d270`; `super::GemLevel`).
    gem_upgrade_cost {
        DUST = 0 "Dust",
        AMBER = 1 "Amber",
        DUST_AND_AMBER = 2 "DustAndAmber",
    }
}

exe_enum! {
    /// `KGemTierUpgradeType`, whether a gem at its tier's highest level may go up a tier (FACT, the
    /// table at `0x14135d2d0`, names paired by string order, INFERRED; `super::GemTier`).
    gem_tier_upgrade {
        CANNOT_UPGRADE = 0 "CannotUpgrade",
        MAX_TIER = 1 "MaxTier",
        INCREMENT_TIER = 2 "IncrementTier",
    }
}

exe_enum! {
    /// `KLockboxRuleType`, how a lockbox's unlock rule opens it (FACT, the table at `0x141358bd0`,
    /// names paired by string order; `super::UnlockRule`). The LOOT BOX window sends Free and Key.
    lockbox_rule {
        FREE = 0 "Free",
        KEY = 1 "Key",
        KARMA = 2 "Karma",
    }
}

/// `KPlayerMetric`, the player counters of 0x1F2 field 0, by value; 0 names none (FACT, the
/// reflected table of the 103-457 exe: its order is not the names' string order, PVPPointsScored
/// is 28; the 103-475 exe's table at `0x1413BB2F0` adds 147 and 148, the Luxion Lands' events).
/// Badge goals and leaderboards read them.
#[rustfmt::skip]
pub const PLAYER_METRICS: [&str; 149] = [
    "", "EnemyKills", "Deaths", "Revives", "Revived", "BlocksDestroyed", "BlocksPlaced",
    "QuestsCompleted", "MagicFindTriggers", "LootDropsSinceMagicFindTrigger", "ItemsDeconstructed",
    "ItemsFished", "BoxesOpened", "DaysLoggedIn", "ConsecutiveDaysLoggedIn",
    "MaxConsecutiveDaysLoggedIn", "ItemsForged", "Purchases", "SecondsLoggedIn", "MarketplaceSales",
    "MarketplacePurchases", "PVPSecondsPlayed", "PVPEnemyKills", "PVPFlagsCaptured",
    "PVPFlagsReturned", "PVPGamesWon", "PVPGamesPlayed", "PVPDeaths", "PVPPointsScored",
    "PVPGamesAFK", "GemUpgradeAttempts", "HeartsSent", "HeartsReceived", "GemsRepaired",
    "InvadersKilled", "PinatasThrown", "PinatasLooted", "ShapestoneMined", "FormiciteMined",
    "InfiniumMined", "GlimCollected", "FluxCollected", "PVPQuickGamesWon", "ChallengesCompleted",
    "DungeonsRank1Completed", "DungeonsRank3Completed", "ClubWorldLiked", "GemStatsFullyUpgraded",
    "GemsFullyUpgraded", "WorldBossesKilled", "ClubXPGained", "FlawlessDreadnoughtUltraKills",
    "FlawlessHydraUltraKills", "FlawlessLunaUltraKills", "FlawlessPinataGodUltraKills",
    "FlawlessProphetUltraKills", "FlawlessSpikewalkerUltraKills", "DreadnoughtNormalKills",
    "DreadnoughtHardKills", "DreadnoughtUltraKills", "HydraNormalKills", "HydraHardKills",
    "HydraUltraKills", "CinnabarMined", "PrimordialFlameMined", "GlacialShardMined",
    "CrystallizedCloudMined", "DarkSoulMined", "GoldenSoulMined", "RampagesCompleted",
    "AdventuresCompleted", "ReliquaryCharged", "PVPBattleRoyaleSecondsPlayed",
    "PVPBattleRoyaleEnemyKills", "PVPBattleRoyaleGamesWon", "PVPBattleRoyaleGamesPlayed",
    "PVPBattleRoyaleDeaths", "PVPBattleRoyaleGamesAFK", "PVPBattleRoyalePowerupsGained",
    "PVPBattleRoyaleSilverRewards", "PVPBattleRoyaleBronzeRewards",
    "PVPBattleRoyaleFirstBloodRewards", "CompanionEggsFound", "GeodeGASModuleUpgrades",
    "PVPBattleRoyaleBombsThrown", "PVPBattleRoyaleDamage", "DungeonsRank5Completed",
    "MoonstoneMined", "QuirkstoneMined", "LunariumMined", "BlazineMined", "SparkziteMined",
    "EverlightMined", "GeminiteMined", "ChronozineMined", "MightstoneMined", "GleamstoneMined",
    "BuilderiteMined", "AncientGearsMined", "BuildersBoxMined", "BuildersChestMined",
    "BuildersVaultMined", "GardeningUpkeeps", "GardeningHarvests", "DungeonsRank5Bonus",
    "ItemsComposted", "BannerWeekDonationTeamA", "BannerWeekDonationTeamB",
    "BannerWeekDonationTeamC", "DeepestPublicDelve", "DeepestPrivateDelve", "PublicDelvesCompleted",
    "PrivateDelvesCompleted", "DeepestChallengeDelve", "ChallengeDelveCompleted",
    "GeodeWorldBossesKilled", "DelvesCompleted", "BardiumMined", "PrestigeLevels",
    "TotalPrestigeLevels", "TotalUpgrades", "PVPBattleRoyalGamesCompleted", "GlUpperMined",
    "GlLowerMined", "ProgressionNodeUnlocked", "ProgressionNodeUpgraded", "ProgressionNodeReset",
    "DungeonsRank5WaveCompleted", "DungeonsHighestRank5Wave", "HartsReceived", "HartsSent",
    "CommunityLeaderboardVote", "EventsDailyLeaderboard", "Helpful", "OreMaxUber1Mined",
    "OreMaxUber2Mined", "OreMaxUber3Mined", "TinyQuestsCompleted", "PetBuffsActivated",
    "ConcurrentPetBuffs", "PVPDeathmatchGamesWon", "PVPDeathmatchEnemyKills", "PVPDeathmatchDamage",
    "PVPTeamDeathmatchGamesWon", "PVPTeamDeathmatchEnemyKills", "PVPTeamDeathmatchDamage",
    "PVPCTFGamesWon", "EventsLuxionLandsWeekly", "EventsLuxionLandsDaily",
];

/// The `KPlayerMetric` value of a name, ASCII case ignored.
#[must_use]
pub fn player_metric(name: &str) -> Option<i64> {
    let at = PLAYER_METRICS
        .iter()
        .skip(1)
        .position(|known| known.eq_ignore_ascii_case(name))?;
    i64::try_from(at + 1).ok()
}

/// The slot types: [`slot_type::ALL`] without `None` (FACT; trvd's `SLOT_TYPES`, the length of
/// 0x84 field 0).
pub const SLOT_TYPE_COUNT: usize = 53;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_enum_names_its_values_once() {
        for all in [
            item_type::ALL,
            item_rarity::ALL,
            appearance_type::ALL,
            collection_type::ALL,
            slot_type::ALL,
            profession::ALL,
        ] {
            for pair in all.windows(2) {
                assert!(pair[0].0 < pair[1].0, "value order: {pair:?}");
            }
            assert_eq!(all[0], (-1, "None"));
        }
        assert_eq!(item_type::name(item_type::PVP_BANNER), Some("PVPBanner"));
        assert_eq!(item_type::name(7), None);
        assert_eq!(item_rarity::name(item_rarity::STELLAR1), Some("Stellar1"));
        assert_eq!(slot_type::name(slot_type::EDIBLE), Some("Edible"));
        assert_eq!(slot_type::ALL.len() - 1, SLOT_TYPE_COUNT);
        assert_eq!(collection_type::ALL.len() - 1, 19);
        // The rarities run without a gap to Mystic5.
        assert_eq!(item_rarity::ALL.len() - 1, 32);
        assert_eq!(item_rarity::MYSTIC5, 31);
    }
}

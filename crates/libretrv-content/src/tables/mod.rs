//! Server-facing tables read from binfabs with the doc §4.5 grammar: classes, the block palette,
//! language strings, items and gear, crafting, forges, loot, fuel, gardening, fishing, badges,
//! leaderboards, the Marketplace, challenges, progression systems, collectables and the
//! activities (adventures).
//!
//! P4 reads these by byte and string scanning; the structural readings here are this project's own
//! (docs/research/p4-content-formats.md §4.4-§6, docs/research/s6-content-census.md §4-§5),
//! checked against build 103-455 by the install tests.

mod abilities;
mod activities;
mod attacks;
mod auction;
mod badges;
mod brains;
mod catalog;
mod challenges;
mod claims;
mod class;
mod class_gear;
mod club_levels;
mod converter;
mod deconstruct;
mod delves;
mod effects;
mod enums;
mod fishing;
mod fuel;
mod gems;
mod items;
mod keys;
mod language;
mod leaderboards;
mod look;
mod loot;
mod mastery;
mod melee;
mod npc_stores;
mod omni;
mod palette;
mod parts;
mod plants;
mod portals;
mod power_rank;
mod progression;
mod recipes;
mod shots;
mod stat_ranges;
mod stations;
mod swing;
mod throw_points;
mod thruster;
mod timed_loot;
mod titles;
mod tower;
mod unlocks;
mod upgrade_trees;
mod upgrades;
mod visibility;

pub use abilities::Picker;
pub use abilities::{
    ALLY_PREFABS, ALLY_SLOT_TYPE, FLASK_PREFABS, ITEM_CHARGES_COMPONENT, ItemCharges,
};
pub use abilities::{ANIMATED_USE, Animated, BLINK_USE, Blink, GRAPPLE_USE, Grapple};
pub use abilities::{
    AbilityUse, AbilityUses, BRAIN_CLASSES, FAN_USE, FINDER_CLASSES, Fan, IGNORED,
    INLINE_EFFECT_CLASSES, ITEM_COMPONENTS, ITEM_EFFECTS_USE, ItemEffects, KindList, LAUNCHER_USE,
    Launcher, MINION_KINDS, MULTISHOT_USE, Melee, Multishot, MultishotRow,
    NAMED_MODIFIERS_COMPONENT, NEVER_HOLDING, NamedModifier, PASSIVE, REQUIREMENTS_COMPONENT,
    REVIVER_USE, RUN, RUN_USES, Readiness, SELF_CAST_USE, SHOOTER_USE, SPAWN_PLACES, SUMMON_USE,
    SelfCast, Shooter, Summon, THROWER_USE, TIMED_USE, Thrower, TimedUse, UseKind,
};
pub use abilities::{BLAST_LEAP_USE, BlastLeap, CHARGED_USE, ChargeTier, Charged};
pub use abilities::{BREATH_USE, Breath, BreathTier, OUT_OF_SCOPE_TAGS};
pub use abilities::{BrainThrow, RANKED_INLINE_CLASS, REDIRECT_AGGRO_EFFECT};
pub use abilities::{CHANNEL_EVENTS, CHANNEL_LONGEST, CHANNEL_USE, ChannelUse};
pub use abilities::{CHARGE_MOVEMENT, Dash, LEAP_MOVEMENT, LeapUse, Rush, TELEPORT_MOVEMENT};
pub use abilities::{CHARGED_THROW_USE, NET_USE, ThrowCharge, ThrowTier};
pub use abilities::{FUEL_PICK_USE, FuelPick, finder_class};
pub use abilities::{PATTERN_USE, PatternShape, SpawnPattern};
pub use activities::{
    ACTIVITIES_DIR, ACTIVITY_META_PATH, ADVENTURE_SOURCE_COMPONENT, Activities, Activity,
    AdventureSource, GOLDEN_THREAD_PATH, HERO_TABLE_PATH, NPC_PREFABS, Objective, Section,
    category as activity_category, source_of,
};
pub use attacks::RETURNER_COMPONENT;
pub use attacks::VARIANT_COMPONENT;
pub use attacks::{
    ABILITY_PREFABS, BlockAttack, BlockAttacks, DAMAGE_PARAMETERS, DASH_COMPONENT, DamageInfo,
    DamageParameters, EXPLOSION_COMPONENT, HealingParameters, MELEE_COMPONENT, MINING_DAMAGE_TYPE,
    PROJECTILE_COMPONENT, SHOOTER_COMPONENT,
};
pub use auction::{AUCTION_DIR, Auction, MAX_PRICE, Tax};
pub use badges::{BADGES_PATH, BadgeGroup, BadgeTable, BadgeTier, Goal};
pub use brains::{NpcBrains, brain_of};
pub use catalog::{
    AUGMENT_COMPONENT, Appearance, Booster, CLUB_CARD_COMPONENT, COIN_COMPONENT,
    COLLECTABLE_COMPONENT, ClubType, CollectionBonus, DECAY_COMPONENT, DecayRule, Equip, Gear, Gem,
    IDENTITY_COMPONENT, ItemCatalog, ItemDef, LOCKBOX_COMPONENT, Lockbox, MOUNT_DATA_COMPONENT,
    Modifier, MountAccessory, MountMovement, RandomUnlock, StatRoll, StoreItem, TOME_COMPONENT,
    TomeDef, UNLOCKER_COMPONENT, UnlockRule, WeightedStat, item_def,
};
pub use catalog::{
    BADGE_COMPONENT, BROADCAST_COMPONENT, BroadcastItem, CONSUMABLE_COMPONENT,
    DRAGON_SOUL_COMPONENT, EXPERIENCE_COIN_COMPONENT, ExperienceCoin, RELIQUARY_COMPONENT,
    TERRAFORMER_COMPONENT, TITLE_ITEM_COMPONENT, TitleItem,
};
pub use challenges::{
    CHALLENGE_PATH, Challenge, ChallengeGoal, ChallengeLevel, ChallengeShow, Challenges,
};
pub use claims::{
    CLAIM_DIR, Claim, Claims, LoginSchedule, NEW_PLAYER_PATH, STAR_BAR_PATH, StarBarTiers,
    template_claim,
};
pub use class::{CLASS_DIR, ClassInfo, class_info, load_classes};
pub use class_gear::{
    ArmorStat, AttachPoint, ClassGear, ParagonRewards, class_gear, load_class_gear,
};
pub use club_levels::{CLUB_LEVELS_PATH, ClubLevelRow, ClubLevels};
pub use converter::{
    BLOCK_CONVERTER, BlockConverter, BlockPart, BlockTransformer, Cells, PutBlock,
};
pub use deconstruct::{
    BLACKLIST_PATH, DECONSTRUCT_PATH, DeconstructBook, Deconstructable, YieldRule, rarity_tag,
};
pub use delves::{
    CHECKPOINT_COMPONENT, Checkpoint, DelveDefaults, ForcedEntry, GATEWAY_COMPONENT, Gateway,
    MATCHMAKER_COMPONENT, MONOLITH_COMPONENT, Matchmaker, MonolithSign, QUEST_LINK_COMPONENT,
    QuestLink, READY_STATION_COMPONENT, ReadyStation,
};
pub use effects::BRAIN_SEARCH;
pub use effects::BodyPart;
pub use effects::NEAR_DEATH_REACH;
pub use effects::Returner;
pub use effects::SLOW_FALL_COMPONENT;
pub use effects::USE_SLOT_COMPONENT;
pub use effects::{
    ABSORB_COMPONENT, Absorb, FUEL_POOLS_COMPONENT, LEECH_COMPONENT, Leech,
    METRIC_INCREMENT_COMPONENT, OBJECTIVE_TRACK_COMPONENT, OBJECTIVE_TRIGGER_COMPONENT,
    ObjectiveChange, REDIRECT_COMPONENT, REMOVABLE_COMPONENT, Redirect, THREAD_REMOVAL_COMPONENT,
};
pub use effects::{
    ALLY_TAG, CANDIDATE_TYPES, CHUNK_ENTITY, COMPONENT_NAMES, Filter, HAS_COMPONENT, HAS_TAG,
    PREVENT_FILTER_TAG, SERVER_ENTITY, component_named,
};
pub use effects::{
    ANIMATION_COMPONENT, APPLY_EFFECTS_COMPONENT, AREA_CAP_COMPONENT, AT_SPAWN_COMPONENT, Applies,
    ApplyEffects, AreaCap, AtSpawn, BARE_EFFECT_COMPONENT, BRAIN_USE_COMPONENT, Behaviour,
    BodyCapsule, Condition, DAMAGE_OVER_TIME_COMPONENT, DamageOverTime, EFFECT_COMPONENTS, Effect,
    EffectBase, EffectDetail, Explosion, FINDER_COMPONENT, Finder, GRAPH_MODE, GrowthScale,
    HEAL_COMPONENT, HIT_GATE_COMPONENT, INTERCEPT_COMPONENT, InlineEffect, Intercept,
    InterceptEntry, MODEL_COMPONENT, Model, NAMED_MODE, PARTICLE_COMPONENT, PERIODIC_COMPONENT,
    PLAYER_KEYS_COMPONENT, PULL_COMPONENT, PULSE_COMPONENT, Periodic, PlayAnimation, Prefab,
    PrefabRig, Prefabs, Projectile, Pulse, RANDOM_VELOCITY, RandomVelocity, Reach, Refreshes,
    Requirements, RigidBody, SCALE_COMPONENT, SET_REMOVAL_COMPONENT, SHIELD_EFFECT_COMPONENT,
    SIGN_COMPONENT, SLOT_SWAP_COMPONENT, SPAWN_PREFABS_COMPONENT, SPAWNER_COMPONENT,
    STAT_EFFECT_COMPONENT, STUN_COMPONENT, SWAP_COMPONENT, Sequence, Shield, SpawnPrefabs, Spawner,
    StatEffect, Stun, Swap, TAGS_COMPONENT, TEXT_KEYS_COMPONENT, TIMED_REMOVAL_COMPONENT,
    TOWN_PORTAL_COMPONENT, TRANSFORM_COMPONENT, TRIGGER_COMPONENT, TextKey, Trigger, prefab_key,
};
pub use effects::{ARC, ArcPlace, RANDOM_IN_RADIUS, Scatter, TARGET, TargetPlace};
pub use effects::{AREA_EFFECT_COMPONENT, AreaEffect, BASIC, BEAM_COMPONENT, Beam, RING, Ring};
pub use effects::{ATTACHED_COMPONENT, FamiliarForm, HitClamp, OwnerCheck};
pub use effects::{AURA_COMPONENT, Aura};
pub use effects::{
    BLOCK_TRIGGER_COMPONENT, BlockEntry, JUMP_STARTED, JUMP_TRIGGER_COMPONENT, NO_BLOCK,
    RIDE_TRIGGER_COMPONENT,
};
pub use effects::{BONE, BoneLaunch, BrainShape, NPC_RANKED, NPC_ZONE, THROW_TARGET, ThrowTarget};
pub use effects::{CLAIM_MODIFIER_COMPONENT, ClaimModifier};
pub use effects::{
    COOLDOWN_CHANGE_COMPONENT, CooldownChange, DROP_COMPONENT, DROP_TABLE_COMPONENT,
    EQUIPMENT_ABILITY_COMPONENT, EquipmentAbility, HOLDER_HIDE_COMPONENT, HolderHide, LootSpec,
    PICKUP_COMPONENT, PickupDrop, RANDOM_EFFECT_COMPONENT, RESIZE_COMPONENT, RandomEffect,
    SLOT_HIDE_COMPONENT, SlotHide, SlotSwap,
};
pub use effects::{COOLDOWN_WATCH_COMPONENT, NO_RIDE_COMPONENT, SAVE_BLOCK_COMPONENT};
pub use effects::{CRIT_ON_TAGS_COMPONENT, CritOnTags, TELEPORT_EFFECT_COMPONENT};
pub use effects::{DAMAGE_MODIFIER_COMPONENT, DamageModifier, SHAPED_HIT_COMPONENT, ShapedHit};
pub use effects::{
    DRAIN_COMPONENT, Drain, HIT_OVERRIDE_COMPONENT, HitOverride, NO_DRAIN, Pull, TAUNT_COMPONENT,
    Taunt,
};
pub use effects::{
    ENERGY_SET_COMPONENT, ENERGY_VFX_COMPONENT, IMMUNITY_COMPONENT, SLOT_COOLDOWN_COMPONENT,
    SetEnergy, SlotCooldown,
};
pub use effects::{
    FORCED_USE_COMPONENT, PLAYER_EVENT_COMPONENT, PlayerEvent, REFLECT_COMPONENT, Reflect,
};
pub use effects::{FUEL_CHANGE_COMPONENT, FUEL_TIERS_COMPONENT, FuelTiers, RENEW_COMPONENT, Renew};
pub use effects::{FUEL_UPGRADES_COMPONENT, FuelUpgrade, FuelUpgrades};
pub use effects::{GRAPPLE_ATTACH_COMPONENT, GRAPPLE_ATTACHED_EFFECT, GrappleAttach};
pub use effects::{LOOT_MODIFIER_COMPONENT, LootModifier};
pub use effects::{
    POLYMORPH_BANNER_HIDE, POLYMORPH_COMPONENT, POLYMORPH_FREE_USE_SLOTS, POLYMORPH_HIDES,
    POLYMORPH_WEAPON_HIDE, Polymorph, StepSounds,
};
pub use effects::{PhaseRule, PhaseWay};
pub use effects::{RANDOM_LISTENER_COMPONENT, USE_TRIGGER_COMPONENT, UseTrigger};
pub use effects::{REMOVE_COMPONENT, Remove};
pub use effects::{SET_ALL, SET_ANY, TagOwner};
pub use effects::{TIER_MANAGER_COMPONENT, TierManager};
pub use effects::{TRANSMUTE_COMPONENT, Transmutation, Transmute};
pub use enums::{
    PLAYER_METRICS, SLOT_TYPE_COUNT, appearance_type, collection_type, gem_level_reward,
    gem_tier_upgrade, gem_upgrade_cost, gem_upgrade_result, item_category, item_rarity, item_type,
    lockbox_rule, player_metric, profession, recipe_item_type, repeat_increase_type, slot_type,
    upgrade_station, upgrade_type,
};
pub use fishing::{
    BAIT_COMPONENT, BAITS_DIR, BOBBER_COMPONENT, Bait, BaitBonus, CANDIDATES, CATCH_PROC_COMPONENT,
    CAUGHT, CatchProc, DAILY_PROCS, FISH_CATCH_COMPONENT, FISH_DIR, FISH_SIZES_PATH, Fish,
    FishingBook, LURE_CHECK_COMPONENT, NET_CATCH_COMPONENT, NET_COMPONENT, NETS_DIR, Net,
    OPEN_CATCH, POLE_COMPONENT, POLES_DIR, POOL_CATCH, POOLS_DIR, PROCS_DIR, Pole, Pool, ProcLink,
    ProcPrefab, RARITY_PATH, SPEED_PATH, TROPHY_PATH, WEIGHT_PATH,
};
pub use fuel::{FUEL_NAMES, FuelDef, FuelDefs, FuelMode};
pub use gems::{
    GEM_DUSTS_PATH, GEM_INSURANCE_PATH, GEM_SLOTS_PATH, GEM_TIERS_PATH, GemDusts, GemInsurance,
    GemLevel, GemSlot, GemSlots, GemStatRange, GemTier, GemTiers,
};
pub use items::{
    ANCHOR_TYPES, PLACEABLE_PREFABS, PLACEMENT_COMPONENT, PlaceableItem, PlaceableItems,
    PlacementMaterial, load_placeable_items, placement, placement_material,
};
pub use keys::{
    CHANNEL, Clip, CreatureKeys, IDLE_STATE, INTERRUPTIBLE, KeyTimes, LEAP_EVENTS, MOVE_STATE,
    MOVESPEED, MoveKeys, PATTERN_EVENTS, ROTATE, ShotKeys, THROW_EVENTS,
};
pub use language::{LANGUAGES_DIR, LanguageFile, LanguageTable, parse_language_file};
pub use leaderboards::{Board, BoardSource, LEADERBOARDS_PATH, LeaderboardTable};
pub use look::{
    ClassHead, ClassLook, EffectMappings, HEAD_POINTS, HEADS_PATH, ParticleMapping,
    SECONDARY_SKIN_DIR, SKIN_DIR, SecondarySkin, Skin, SkinBody, SkinPart, Skins, SoundMapping,
    class_effects, class_heads, class_look, load_skins, secondary_skin, skin,
};
pub use loot::{
    AppearanceGroup, AppearancePool, AppearancePools, DAILY_BONUS_PATH, DailyBonuses, LOOT_DIR,
    appearance_pool,
};
pub use mastery::{
    GEODE_MASTERY_PATH, GEODE_MULTIPLIERS_PATH, MASTERY_PATH, MULTIPLIERS_PATH, MasteryGrant,
    MasteryReward, MasteryTable, PVP_MASTERY_PATH,
};
pub use mastery::{Multipliers, reward_kind};
pub use melee::{
    BrainSwing, MELEE_BONE_FIELD, MELEE_SECOND_BONE_FIELD, MELEE_SHAPE_FIELD, MeleeShape,
    MeleeVolume,
};
pub use npc_stores::{NPC_STORE_COMPONENT, NpcStores, npc_store_catalogs};
pub use omni::{OMNI_COMPONENT, Omni, omni};
pub use palette::{BLOCK_MAPPING_PATH, BlockPalette, PaletteEntry, load_block_palette};
pub use parts::{PartEntry, RigPiece};
pub use plants::{
    DAY_START, GARDENING_COMPONENT, GARDENING_PATH, GardenPlant, Gardening, INSTA_GROWER_COMPONENT,
    InstaGrower, Outcome, PLANT_PREFABS, PLANTS_PATH, Period, PlantItem, Plants, ResourcePlant,
    SEED_PREFABS, SPONGE_COMPONENT, SPROUT_KIND, SPROUTS_PATH, Sponge, Sprout, UPKEEP_COMPONENT,
    Upkeep, WATERING_CAN_COMPONENT, WateringCan,
};
pub use portals::{
    ADVENTURE_PORTAL, GEODE_HUB, HUB_PORTAL, LINKED_PORTAL_COMPONENT, OpenPortal,
    PLACED_OBJECT_COMPONENT, PlacedPortal, PortalBook, SKY_PORTAL, TUTORIAL_PORTAL, linked_colour,
};
pub use power_rank::{POWER_RANK_PATH, PowerRankTable, power_rank_key};
pub use progression::{
    Grant, Node, PROGRESSION_DIR, ProgressionSystem, ProgressionSystems, Root, UPGRADE_TREES_DIR,
    UPGRADES_DIR, Upgrade, reset_mode,
};
pub use recipes::{
    Collectable, Param, RECIPE_COLLECTION_PATH, RECIPE_DIR, Recipe, RecipeBook, RecipeItem,
    Requirement, collection_groups,
};
pub use shots::{CreatureShots, SHOT_EVENT, SIDE_SHOT_EVENTS, ShotEvent, ShotTimes};
pub use stat_ranges::{STAT_RANGE_PATHS, StatRange, StatRanges};
pub use stations::{
    CRAFTING_COMPONENT, Category, INTERACTION_REQUIREMENT_COMPONENT, PROFESSION_DIR,
    PROGRESSION_BENCH_COMPONENT, ProfessionTier, Professions, REFILLER_COMPONENT, Refiller,
    STATION_COMPONENT, Station, StationBook, interaction_requirements,
};
pub use swing::{
    ChannelRig, ClassChannels, CreatureSwings, MELEE_STATE_FIELD, SAMPLE_RATE, SwingCycle,
    SwingPath, SwingSample, Swings,
};
pub use throw_points::{
    DEFAULT_THROW_POINT, REST_STATE, THROW_BONE, THROW_STATE, ThrowPoint, ThrowPoints,
};
pub use thruster::{THRUSTER_COMPONENT, Thruster, thruster};
pub use timed_loot::{
    EGG_TIMER_COMPONENT, HASTENER_COMPONENT, Hastener, Influence, LootTimer, TimerKind, unlockers,
};
pub use titles::{Title, TitleBook, TitleLocation, text_object};
pub use tower::{FLOOR_SETS_PATH, FloorLevel, FloorSet, FloorSets};
pub use unlocks::{UNLOCKS_PATH, Unlocks};
pub use upgrade_trees::{TreeNode, UPGRADABLE_COMPONENT, UpgradeTree, UpgradeTrees};
pub use upgrades::{
    ITEM_UPGRADES_PATH, ItemUpgrades, Material, Offer, UPGRADE_STATION_COMPONENT, UpgradeStation,
};
pub use visibility::{VISIBILITY_FLAG_COMPONENT, VisibilityGates};

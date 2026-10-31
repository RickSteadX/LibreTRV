//! Server-facing tables extracted from binfabs with the doc §4.5 grammar: the class list, the block
//! palette, the language strings, and the items with what gear needs besides them (the power rank
//! table, the appearance pools, the gem slots and tiers, the classes' gear and the exe's item enums).
//!
//! P4 reads these by byte and string scanning (`P4/models/trove/prefab_ally.py:453-504` for language
//! tables); the structural readings here are this project's own (docs/research/p4-content-formats.md
//! §4.4-§6 and docs/research/s6-content-census.md §4-§5), checked against build 103-455 by the
//! install tests.

mod abilities;
mod attacks;
mod catalog;
mod class;
mod class_gear;
mod effects;
mod enums;
mod gems;
mod items;
mod language;
mod look;
mod loot;
mod mastery;
mod melee;
mod palette;
mod power_rank;
mod swing;
mod throw_points;

pub use abilities::{
    AbilityUse, AbilityUses, FINDER_CLASSES, IGNORED, INLINE_EFFECT_CLASSES, ITEM_COMPONENTS,
    ITEM_EFFECTS_USE, ItemEffects, KindList, LAUNCHER_USE, NAMED_MODIFIERS_COMPONENT,
    NamedModifier, PASSIVE, REQUIREMENTS_COMPONENT, RUN, RUN_USES, Readiness, SELF_CAST_USE,
    SHOOTER_USE, SUMMON_USE, SelfCast, Shooter, Summon, THROWER_USE, Thrower, UseKind,
};
pub use attacks::{
    ABILITY_PREFABS, BlockAttack, BlockAttacks, DAMAGE_PARAMETERS, DASH_COMPONENT, DamageInfo,
    DamageParameters, EXPLOSION_COMPONENT, MELEE_COMPONENT, MINING_DAMAGE_TYPE,
    PROJECTILE_COMPONENT, SHOOTER_COMPONENT,
};
pub use catalog::{
    AUGMENT_COMPONENT, Appearance, CollectionBonus, Equip, Gear, Gem, IDENTITY_COMPONENT,
    ItemCatalog, ItemDef, Modifier, StatRoll, WeightedStat, item_def,
};
pub use class::{CLASS_DIR, ClassInfo, class_info, load_classes};
pub use class_gear::{ArmorStat, AttachPoint, ClassGear, class_gear, load_class_gear};
pub use effects::{
    APPLY_EFFECTS_COMPONENT, AT_SPAWN_COMPONENT, ApplyEffects, AtSpawn, BARE_EFFECT_COMPONENT,
    Behaviour, BodyCapsule, DAMAGE_OVER_TIME_COMPONENT, DamageOverTime, EFFECT_COMPONENTS, Effect,
    EffectBase, EffectDetail, Explosion, FINDER_COMPONENT, Finder, INTERCEPT_COMPONENT,
    InlineEffect, Intercept, InterceptEntry, MAX_SEQUENCES, MODEL_COMPONENT, Model, Prefab,
    Prefabs, Projectile, Reach, RigidBody, SHIELD_EFFECT_COMPONENT, SLOT_SWAP_COMPONENT,
    SPAWN_PREFABS_COMPONENT, SPAWNER_COMPONENT, STAT_EFFECT_COMPONENT, STUN_COMPONENT,
    SWAP_COMPONENT, Sequence, Shield, SpawnPrefabs, Spawner, StatEffect, Stun, Swap,
    TAGS_COMPONENT, TIMED_REMOVAL_COMPONENT, TRANSFORM_COMPONENT, prefab_key,
};
pub use enums::{
    SLOT_TYPE_COUNT, appearance_type, collection_type, item_rarity, item_type, slot_type,
};
pub use gems::{
    GEM_SLOTS_PATH, GEM_TIERS_PATH, GemSlot, GemSlots, GemStatRange, GemTier, GemTiers,
};
pub use items::{
    ANCHOR_TYPES, PLACEABLE_PREFABS, PLACEMENT_COMPONENT, PlaceableItem, PlaceableItems,
    PlacementMaterial, load_placeable_items, placement, placement_material,
};
pub use language::{LANGUAGES_DIR, LanguageFile, LanguageTable, parse_language_file};
pub use look::{
    ClassLook, EffectMappings, ParticleMapping, SECONDARY_SKIN_DIR, SKIN_DIR, SecondarySkin, Skin,
    SkinPart, Skins, SoundMapping, class_effects, class_look, load_skins, secondary_skin, skin,
};
pub use loot::{AppearanceGroup, AppearancePool, AppearancePools, LOOT_DIR, appearance_pool};
pub use mastery::{MASTERY_PATH, MasteryReward, MasteryTable, reward_kind};
pub use melee::{MELEE_BONE_FIELD, MELEE_SHAPE_FIELD, MeleeShape, MeleeVolume};
pub use palette::{
    BLOCK_MAPPING_PATH, BlockPalette, GENERIC_COLOUR_DIRS, GENERIC_MATERIAL_DIR,
    GENERIC_MATERIAL_PREFIXES, PaletteEntry, generic_blocks, load_block_palette,
};
pub use power_rank::{POWER_RANK_PATH, PowerRankTable, power_rank_key};
pub use swing::{MELEE_STATE_FIELD, SAMPLE_RATE, SwingCycle, SwingPath, SwingSample, Swings};
pub use throw_points::{
    DEFAULT_THROW_POINT, REST_STATE, THROW_BONE, THROW_STATE, ThrowPoint, ThrowPoints,
};

//! Server-facing tables extracted from binfabs with the doc §4.5 grammar: the class list, the block
//! palette, the language strings, and the items with what gear needs besides them (the power rank
//! table, the appearance pools, the gem slots and tiers, the classes' gear and the exe's item enums).
//!
//! P4 reads these by byte and string scanning (`P4/models/trove/prefab_ally.py:453-504` for language
//! tables); the structural readings here are this project's own (docs/research/p4-content-formats.md
//! §4.4-§6 and docs/research/s6-content-census.md §4-§5), checked against build 103-455 by the
//! install tests.

mod catalog;
mod class;
mod class_gear;
mod enums;
mod gems;
mod items;
mod language;
mod look;
mod loot;
mod palette;
mod power_rank;

pub use catalog::{
    Appearance, CollectionBonus, Equip, Gear, Gem, IDENTITY_COMPONENT, ItemCatalog, ItemDef,
    Modifier, StatRoll, item_def,
};
pub use class::{CLASS_DIR, ClassInfo, class_info, load_classes};
pub use class_gear::{ArmorStat, AttachPoint, ClassGear, class_gear, load_class_gear};
pub use enums::{
    SLOT_TYPE_COUNT, appearance_type, collection_type, item_rarity, item_type, slot_type,
};
pub use gems::{GEM_SLOTS_PATH, GEM_TIERS_PATH, GemSlot, GemSlots, GemTiers};
pub use items::{
    ANCHOR_TYPES, PLACEABLE_PREFABS, PLACEMENT_COMPONENT, PlaceableItem, PlaceableItems,
    PlacementMaterial, load_placeable_items, placement, placement_material,
};
pub use language::{LANGUAGES_DIR, LanguageFile, LanguageTable, parse_language_file};
pub use look::{ClassLook, SKIN_DIR, Skin, SkinPart, class_look, skin};
pub use loot::{AppearanceGroup, AppearancePool, AppearancePools, LOOT_DIR, appearance_pool};
pub use palette::{
    BLOCK_MAPPING_PATH, BlockPalette, GENERIC_COLOUR_DIRS, GENERIC_MATERIAL_DIR,
    GENERIC_MATERIAL_PREFIXES, PaletteEntry, generic_blocks, load_block_palette,
};
pub use power_rank::{POWER_RANK_PATH, PowerRankTable, power_rank_key};

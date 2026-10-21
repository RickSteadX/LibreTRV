//! Server-facing tables extracted from binfabs with the doc §4.5 grammar: the class list, the block
//! palette and the language strings.
//!
//! P4 reads these by byte and string scanning (`P4/models/trove/prefab_ally.py:453-504` for language
//! tables); the structural readings here are this project's own (docs/research/p4-content-formats.md
//! §4.4-§6 and docs/research/s6-content-census.md §4-§5), checked against build 103-455 by the
//! install tests.

mod class;
mod items;
mod language;
mod look;
mod palette;

pub use class::{CLASS_DIR, ClassInfo, class_info, load_classes};
pub use items::{
    ANCHOR_TYPES, PLACEABLE_PREFABS, PLACEMENT_COMPONENT, PlaceableItem, PlaceableItems,
    PlacementMaterial, load_placeable_items, placement, placement_material,
};
pub use language::{LANGUAGES_DIR, LanguageFile, LanguageTable, parse_language_file};
pub use look::{ClassLook, SKIN_DIR, Skin, SkinPart, class_look, skin};
pub use palette::{
    BLOCK_MAPPING_PATH, BlockPalette, GENERIC_COLOUR_DIRS, GENERIC_MATERIAL_DIR,
    GENERIC_MATERIAL_PREFIXES, PaletteEntry, generic_blocks, load_block_palette,
};

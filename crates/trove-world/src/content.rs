//! The game content the world needs: the block palette and the class table.

use trove_content::Install;
use trove_content::tables::{self, LanguageTable};

use crate::block::BlockCatalog;
use crate::class::ClassCatalog;
use crate::error::WorldError;

/// Block palette and class table, shared by every instance.
#[derive(Clone, Debug)]
pub struct WorldContent {
    /// The block palette.
    pub blocks: BlockCatalog,
    /// The classes players may switch to.
    pub classes: ClassCatalog,
}

impl WorldContent {
    /// Content from catalogs built elsewhere (fixtures, or a class numbering learned from S7c).
    pub fn new(blocks: BlockCatalog, classes: ClassCatalog) -> Self {
        Self { blocks, classes }
    }

    /// Reads the palette (`prefabs/blocks/mapping/mapping.binfab`), the placeable items
    /// (`prefabs/placeable/**`, [`BlockCatalog::with_items`]) and the class table
    /// (`prefabs/class/*.binfab`, display names from `languages/<locale>/`) from the user's install.
    /// Only archive files are read, through trove-content.
    pub fn from_install(install: &Install, locale: &str) -> Result<Self, WorldError> {
        let language = LanguageTable::load(install, locale)?;
        let classes = ClassCatalog::from_classes(&tables::load_classes(install, &language)?)?;
        let items = tables::load_placeable_items(install)?;
        let blocks = BlockCatalog::from_palette(&tables::load_block_palette(install)?)?
            .with_items(&items)?;
        tracing::info!(
            palette = blocks.palette_len(),
            blocks = blocks.len(),
            placeable_items = items.len(),
            classes = classes.len(),
            "world content loaded from the install"
        );
        Ok(Self { blocks, classes })
    }
}

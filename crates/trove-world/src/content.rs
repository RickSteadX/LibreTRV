//! The game content the world needs: the block palette, the items that place objects and the
//! class table.

use trove_content::Install;
use trove_content::tables::{self, LanguageTable};

use crate::block::BlockCatalog;
use crate::class::ClassCatalog;
use crate::error::WorldError;
use crate::objects::ObjectCatalog;

/// Block palette, object items and class table, shared by every instance.
#[derive(Clone, Debug)]
pub struct WorldContent {
    /// The block palette.
    pub blocks: BlockCatalog,
    /// The classes players may switch to.
    pub classes: ClassCatalog,
    /// The held items that place objects ([`ObjectCatalog`]); empty unless given.
    pub objects: ObjectCatalog,
}

impl WorldContent {
    /// Content from catalogs built elsewhere (fixtures, or a class numbering learned from S7c),
    /// with no object items ([`WorldContent::with_objects`]).
    pub fn new(blocks: BlockCatalog, classes: ClassCatalog) -> Self {
        Self {
            blocks,
            classes,
            objects: ObjectCatalog::default(),
        }
    }

    /// This content with `objects` as its object items.
    #[must_use]
    pub fn with_objects(mut self, objects: ObjectCatalog) -> Self {
        self.objects = objects;
        self
    }

    /// Reads the palette (`prefabs/blocks/mapping/mapping.binfab`), the placeable items
    /// (`prefabs/placeable/**`, [`BlockCatalog::with_items`] and [`ObjectCatalog::from_items`],
    /// which keeps an object item only when its object's prefab is in the install) and the class
    /// table (`prefabs/class/*.binfab`, display names from `languages/<locale>/`) from the user's
    /// install. Only archive files are read, through trove-content.
    pub fn from_install(install: &Install, locale: &str) -> Result<Self, WorldError> {
        let language = LanguageTable::load(install, locale)?;
        let classes = ClassCatalog::from_classes(&tables::load_classes(install, &language)?)?;
        let items = tables::load_placeable_items(install)?;
        let blocks = BlockCatalog::from_palette(&tables::load_block_palette(install)?)?
            .with_items(&items)?;
        let objects = ObjectCatalog::from_items(&items, &blocks, |path| {
            install.entry(&format!("prefabs/{path}.binfab")).is_some()
        });
        tracing::info!(
            palette = blocks.palette_len(),
            blocks = blocks.len(),
            placeable_items = items.len(),
            object_items = objects.len(),
            classes = classes.len(),
            "world content loaded from the install"
        );
        Ok(Self {
            blocks,
            classes,
            objects,
        })
    }
}

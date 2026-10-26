//! The game content the world needs: the block palette, the items that place objects, the class
//! table and the item catalog.

use trove_content::Install;
use trove_content::tables::{self, ItemCatalog, LanguageTable};

use crate::block::BlockCatalog;
use crate::class::ClassCatalog;
use crate::error::WorldError;
use crate::objects::ObjectCatalog;

/// Block palette, object items, class table and item catalog, shared by every instance.
#[derive(Clone, Debug)]
pub struct WorldContent {
    /// The block palette.
    pub blocks: BlockCatalog,
    /// The classes players may switch to.
    pub classes: ClassCatalog,
    /// The held items that place objects ([`ObjectCatalog`]); empty unless given.
    pub objects: ObjectCatalog,
    /// What each item prefab is ([`ItemCatalog`]), which the inventory asks how items stack and
    /// where they go ([`crate::Inventory`]); empty unless given.
    pub items: ItemCatalog,
}

impl WorldContent {
    /// Content from catalogs built elsewhere (fixtures, or a class numbering learned from S7c),
    /// with no object items ([`WorldContent::with_objects`]) and no item catalog
    /// ([`WorldContent::with_items`]).
    pub fn new(blocks: BlockCatalog, classes: ClassCatalog) -> Self {
        Self {
            blocks,
            classes,
            objects: ObjectCatalog::default(),
            items: ItemCatalog::default(),
        }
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
        self.items = items;
        self
    }

    /// Reads the palette (`prefabs/blocks/mapping/mapping.binfab`), the placeable items
    /// (`prefabs/placeable/**`, [`BlockCatalog::with_items`] and [`ObjectCatalog::from_items`],
    /// which keeps an object item only when its object's prefab is in the install), the class
    /// table (`prefabs/class/*.binfab`, display names from `languages/<locale>/`) and the item
    /// catalog (every item prefab, [`ItemCatalog::load`]) from the user's install. Only archive
    /// files are read, through trove-content.
    pub fn from_install(install: &Install, locale: &str) -> Result<Self, WorldError> {
        let language = LanguageTable::load(install, locale)?;
        let classes = ClassCatalog::from_classes(&tables::load_classes(install, &language)?)?;
        let items = tables::load_placeable_items(install)?;
        let blocks = BlockCatalog::from_palette(&tables::load_block_palette(install)?)?
            .with_items(&items)?;
        let objects = ObjectCatalog::from_items(&items, &blocks, |path| {
            install.entry(&format!("prefabs/{path}.binfab")).is_some()
        });
        let catalog = ItemCatalog::load(install)?;
        tracing::info!(
            palette = blocks.palette_len(),
            blocks = blocks.len(),
            placeable_items = items.len(),
            object_items = objects.len(),
            classes = classes.len(),
            items = catalog.len(),
            "world content loaded from the install"
        );
        Ok(Self {
            blocks,
            classes,
            objects,
            items: catalog,
        })
    }
}

//! The game content the world needs: the block palette, the items that place objects, the class
//! table with each class's level records, the item catalog, the power rank table and the gem
//! tiers.

use std::collections::BTreeMap;
use trove_content::Install;

use trove_content::tables::{
    self, ClassGear, GemTiers, ItemCatalog, LanguageTable, PowerRankTable,
};

use crate::block::BlockCatalog;
use crate::class::ClassCatalog;
use crate::error::WorldError;
use crate::objects::ObjectCatalog;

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
    /// where they go ([`crate::Inventory`]); empty unless given.
    pub items: ItemCatalog,
    /// Each gem tier's highest level ([`GemTiers`]); empty unless given.
    pub gem_tiers: GemTiers,
    /// Each class's gear table by file stem ([`ClassGear`]): the weapon types it equips
    /// ([`crate::gear`]), its level records and its armor sources ([`crate::stats`]); empty unless
    /// given, when a class equips only what any class does and its level adds its power rank
    /// alone.
    pub class_gear: BTreeMap<String, ClassGear>,
    /// The power rank of each key ([`PowerRankTable`], [`crate::stats`]); empty unless given,
    /// when every key's power rank is 0.
    pub power_ranks: PowerRankTable,
}

impl WorldContent {
    /// Content from catalogs built elsewhere (fixtures, or a class numbering learned from S7c),
    /// with no object items ([`WorldContent::with_objects`]), no item catalog
    /// ([`WorldContent::with_items`]), no gem tiers ([`WorldContent::with_gem_tiers`]), no class
    /// gear tables ([`WorldContent::with_class_gear`]) and no power rank table
    /// ([`WorldContent::with_power_ranks`]).
    pub fn new(blocks: BlockCatalog, classes: ClassCatalog) -> Self {
        Self {
            blocks,
            classes,
            objects: ObjectCatalog::default(),
            items: ItemCatalog::default(),
            gem_tiers: GemTiers::default(),
            class_gear: BTreeMap::new(),
            power_ranks: PowerRankTable::default(),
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

    /// This content with `gem_tiers` as its gem tiers.
    #[must_use]
    pub fn with_gem_tiers(mut self, gem_tiers: GemTiers) -> Self {
        self.gem_tiers = gem_tiers;
        self
    }

    /// This content with `gear` as its classes' gear tables, by file stem.
    #[must_use]
    pub fn with_class_gear(mut self, gear: BTreeMap<String, ClassGear>) -> Self {
        self.class_gear = gear;
        self
    }

    /// This content with `ranks` as its power rank table.
    #[must_use]
    pub fn with_power_ranks(mut self, ranks: PowerRankTable) -> Self {
        self.power_ranks = ranks;
        self
    }

    /// Reads the palette (`prefabs/blocks/mapping/mapping.binfab`), the placeable items
    /// (`prefabs/placeable/**`, [`BlockCatalog::with_items`] and [`ObjectCatalog::from_items`],
    /// which keeps an object item only when its object's prefab is in the install), the class
    /// table (`prefabs/class/*.binfab`, display names from `languages/<locale>/`) and the item
    /// catalog (every item prefab, [`ItemCatalog::load`]), the gem tiers
    /// (`prefabs/gems/meta/gem_upgradedata.binfab`, [`GemTiers::load`]), the classes' gear tables
    /// ([`tables::load_class_gear`]) and the power rank table
    /// (`prefabs/meta/powerrank.binfab`, [`PowerRankTable::load`]) from the user's install. Only
    /// archive files are read, through trove-content.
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
        let gem_tiers = GemTiers::load(install)?;
        let class_gear = tables::load_class_gear(install)?;
        let power_ranks = PowerRankTable::load(install)?;
        tracing::info!(
            palette = blocks.palette_len(),
            blocks = blocks.len(),
            placeable_items = items.len(),
            object_items = objects.len(),
            classes = classes.len(),
            items = catalog.len(),
            gem_tiers = gem_tiers.len(),
            power_ranks = power_ranks.len(),
            "world content loaded from the install"
        );
        Ok(Self {
            blocks,
            classes,
            objects,
            items: catalog,
            gem_tiers,
            class_gear,
            power_ranks,
        })
    }
}

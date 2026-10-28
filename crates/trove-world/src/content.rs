//! The game content the world needs: the block palette, the items that place objects, the class
//! table with each class's level records, the item catalog, the power rank table, the gem
//! tiers, and the class abilities' uses with the effects and ability entities they reach.

use std::collections::BTreeMap;
use std::sync::Arc;
use trove_content::Install;

use trove_content::tables::{
    self, AbilityUses, ClassGear, Effects, GemSlots, GemTiers, ItemCatalog, LanguageTable,
    MasteryTable, PowerRankTable,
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
    /// The Trove mastery track ([`MasteryTable`], [`crate::progress::Mastery`]; docs/gear-plan.md
    /// step 9c); empty unless given, when no mastery level gives a power rank.
    pub mastery: MasteryTable,
    /// The display names of the items and of the loot pools' looks, by name key, from the
    /// language table; empty unless given ([`WorldContent::find_items`] then matches prefabs
    /// alone).
    pub names: BTreeMap<String, String>,
    /// What the host knows of each kind of mob by its name (troved: its prefab's attack, body
    /// and a boss's moves, [`crate::mobs::MobKind`]); empty unless given, when every mob is born
    /// a plain melee mob.
    pub mob_kinds: BTreeMap<String, crate::mobs::MobKind>,
    /// What each class ability does when used, and whether the engine can run all of it
    /// ([`AbilityUses`], docs/abilities-plan.md step 1, assessed against [`WorldContent::effects`]
    /// when loaded), which the ability engine runs on the world's tick. Read from the install
    /// ([`WorldContent::from_install`]) or given ([`WorldContent::with_abilities`]); empty
    /// otherwise, when no ability is engine-ready.
    pub abilities: AbilityUses,
    /// The effects and ability entities the class abilities reach ([`Effects`]); read or given
    /// with [`WorldContent::abilities`].
    pub effects: Effects,
    /// The mobs, biomes and tiers of the data files ([`crate::data`]): the built-in ones.
    pub data: Arc<crate::data::Data>,
}

impl WorldContent {
    /// Content from catalogs built elsewhere (fixtures, or a class numbering learned from S7c),
    /// with no object items ([`WorldContent::with_objects`]), no item catalog
    /// ([`WorldContent::with_items`]), no gem tiers ([`WorldContent::with_gem_tiers`]), no class
    /// gear tables ([`WorldContent::with_class_gear`]), no power rank table
    /// ([`WorldContent::with_power_ranks`]) and no ability tables
    /// ([`WorldContent::with_abilities`], [`WorldContent::with_effects`]).
    pub fn new(blocks: BlockCatalog, classes: ClassCatalog) -> Self {
        Self {
            blocks,
            classes,
            objects: ObjectCatalog::default(),
            items: ItemCatalog::default(),
            gem_tiers: GemTiers::default(),
            gem_slots: GemSlots::default(),
            class_gear: BTreeMap::new(),
            power_ranks: PowerRankTable::default(),
            mastery: MasteryTable::default(),
            names: BTreeMap::new(),
            mob_kinds: BTreeMap::new(),
            abilities: AbilityUses::default(),
            effects: Effects::default(),
            data: Arc::clone(crate::data::Data::builtin()),
        }
    }

    /// This content with `abilities` as the class abilities' uses.
    #[must_use]
    pub fn with_abilities(mut self, abilities: AbilityUses) -> Self {
        self.abilities = abilities;
        self
    }

    /// This content with `effects` as the prefabs the class abilities reach.
    #[must_use]
    pub fn with_effects(mut self, effects: Effects) -> Self {
        self.effects = effects;
        self
    }

    /// This content with `kinds` as what it knows of each kind of mob.
    #[must_use]
    pub fn with_mob_kinds(mut self, kinds: BTreeMap<String, crate::mobs::MobKind>) -> Self {
        self.mob_kinds = kinds;
        self
    }

    /// The seed of the data's mob `kind` of `rank` at zone level `level`: its tier's health,
    /// stats and swing ([`crate::mobs::TierStats`]) with what is known of its kind.
    #[must_use]
    pub fn mob_seed(
        &self,
        kind: crate::data::MobId,
        level: u8,
        rank: crate::mobs::MobRank,
    ) -> crate::mobs::MobSeed {
        let kind = self.data.mob(kind).name.as_str();
        let seed = crate::mobs::MobSeed::of_tier(kind, &self.data, level, rank);
        match self.mob_kinds.get(kind) {
            Some(known) => seed.with_kind(known),
            None => seed,
        }
    }

    /// This content with `names` as its display names, by name key.
    #[must_use]
    pub fn with_names(mut self, names: BTreeMap<String, String>) -> Self {
        self.names = names;
        self
    }

    /// The display name of the item `def`.
    #[must_use]
    pub fn item_name(&self, def: &trove_content::tables::ItemDef) -> Option<&str> {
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
        self.items = items;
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

    /// This content with `mastery` as its Trove mastery track.
    #[must_use]
    pub fn with_mastery(mut self, mastery: MasteryTable) -> Self {
        self.mastery = mastery;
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
    /// (`prefabs/gems/meta/gem_upgradedata.binfab`, [`GemTiers::load`]), the gem slots
    /// (`prefabs/gems/meta/gem_gemuserinfo.binfab`, [`GemSlots::load`]), the classes' gear tables
    /// ([`tables::load_class_gear`]) and the power rank table
    /// (`prefabs/meta/powerrank.binfab`, [`PowerRankTable::load`]) and the Trove mastery track
    /// (`prefabs/meta/meta.binfab`, [`MasteryTable::load`]) and the class abilities' uses with
    /// the prefabs they reach (`prefabs/class/*.binfab`, `prefabs/abilities/**`,
    /// [`AbilityUses::load`]) from the user's install. Only archive files are read, through
    /// trove-content.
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
        let pools = tables::AppearancePools::load(install)?;
        let looks = pools
            .pools
            .iter()
            .flat_map(|pool| pool.appearances().map(|look| &look.name_key));
        let names = catalog
            .items
            .iter()
            .map(|item| &item.name_key)
            .chain(looks)
            .filter_map(|key| Some((key.clone(), language.get(key)?.to_owned())))
            .collect();
        let gem_tiers = GemTiers::load(install)?;
        let gem_slots = GemSlots::load(install)?;
        let class_gear = tables::load_class_gear(install)?;
        let power_ranks = PowerRankTable::load(install)?;
        let mastery = MasteryTable::load(install)?;
        let (abilities, effects) = AbilityUses::load(install)?;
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
            ability_prefabs = effects.len(),
            ability_prefabs_missing = effects.missing().count() + abilities.missing().count(),
            ability_prefabs_unreadable = effects.unreadable().count(),
            abilities_engine_ready = abilities.engine_ready_count(),
            "world content loaded from the install"
        );
        Ok(Self {
            blocks,
            classes,
            objects,
            items: catalog,
            gem_tiers,
            gem_slots,
            class_gear,
            power_ranks,
            mastery,
            names,
            mob_kinds: BTreeMap::new(),
            abilities,
            effects,
            data: Arc::clone(crate::data::Data::builtin()),
        })
    }
}

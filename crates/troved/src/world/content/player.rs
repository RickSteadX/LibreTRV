//! A player as the hub entry gets it from troved's records ([`PlayerProfile`]), and the ids of its
//! own entity ([`OwnIds`]).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use trove_world::Progress;
use trove_world::inventory::Inventory;
use trove_world::stats::StatSheet;

/// A player as its own entity shows it ([`super::HubEntry::player_loaded_messages`]), and as the
/// other players see it ([`super::HubEntry::others_entity`]). `Debug` leaves the name, the health,
/// the items and the stats out.
#[derive(Clone, PartialEq)]
#[non_exhaustive]
pub struct PlayerProfile {
    /// The in-game name (the account's display name); empty for an entry troved did not fill in.
    pub name: String,
    /// The active class's wire number (crate::world::classes).
    pub active_class: i64,
    /// The wire numbers of the classes the player owns, the active one included.
    pub owned_classes: Vec<i64>,
    /// Where the player stands.
    pub position: [f32; 3],
    /// Its facing, a yaw in radians.
    pub facing: f32,
    /// Its current health, for the others' view; `None` gives the content's maximum.
    pub health: Option<f64>,
    /// Its progress in its classes, by wire number; a class without an entry is at
    /// [`Progress::START`] (`trove_world::progress`).
    pub progress: BTreeMap<i64, Progress>,
    /// The collectable it chose of each collection kind (`KCollectionType` to key,
    /// [`super::COLLECTION_KINDS`]); a kind without one takes the builder's first.
    pub selected: BTreeMap<i64, String>,
    /// What it holds, as trove-world keeps it (`trove_world::Registry::inventory`): its containers
    /// with their items and its quick slots.
    pub inventory: Inventory,
    /// Its stats, as trove-world keeps them (`trove_world::Registry::stats`); `None` gives the
    /// builder's base stats with no modifier.
    pub stats: Option<StatSheet>,
    /// The slot types whose class inventory piece it unbound (`trove_world::Registry::unequip`),
    /// which its equipment leaves unbound.
    pub unbound: BTreeSet<i64>,
    /// The styles it put over its gear, by class wire number and then item type: the style's
    /// name (0x1B6, `super::look`).
    pub styles: BTreeMap<i64, BTreeMap<i64, String>>,
    /// The hide bits of its weapon slot, element 0 of 0x84 field 2, as its client last set them
    /// (riding, gliding, building; `crate::world::actions`): while any is set its weapon is off
    /// its model.
    pub weapon_hidden: i64,
}

impl PlayerProfile {
    /// A player named `name` in class `active_class` (a wire number), owning that class only,
    /// at `position`, facing yaw 0, with no current health given, holding nothing in the
    /// standard containers ([`Inventory::new`]).
    #[must_use]
    pub fn new(name: impl Into<String>, active_class: i64, position: [f32; 3]) -> Self {
        Self {
            name: name.into(),
            active_class,
            owned_classes: vec![active_class],
            position,
            facing: 0.0,
            health: None,
            progress: BTreeMap::new(),
            selected: BTreeMap::new(),
            inventory: Inventory::new(),
            stats: None,
            unbound: BTreeSet::new(),
            styles: BTreeMap::new(),
            weapon_hidden: 0,
        }
    }

    /// This profile with `styles` (see [`PlayerProfile::styles`]).
    #[must_use]
    pub fn with_styles(mut self, styles: BTreeMap<i64, BTreeMap<i64, String>>) -> Self {
        self.styles = styles;
        self
    }

    /// This profile with its weapon's hide bits (see [`PlayerProfile::weapon_hidden`]).
    #[must_use]
    pub fn with_weapon_hidden(mut self, hidden: i64) -> Self {
        self.weapon_hidden = hidden;
        self
    }

    /// This profile with `unbound` (see [`PlayerProfile::unbound`]).
    #[must_use]
    pub fn with_unbound(mut self, unbound: BTreeSet<i64>) -> Self {
        self.unbound = unbound;
        self
    }

    /// This profile with `stats` (see [`PlayerProfile::stats`]).
    #[must_use]
    pub fn with_stats(mut self, stats: Option<StatSheet>) -> Self {
        self.stats = stats;
        self
    }

    /// This profile holding `inventory`.
    #[must_use]
    pub fn with_inventory(mut self, inventory: Inventory) -> Self {
        self.inventory = inventory;
        self
    }

    /// This profile with the collectables it chose, by collection kind.
    #[must_use]
    pub fn with_selected(mut self, selected: BTreeMap<i64, String>) -> Self {
        self.selected = selected;
        self
    }

    /// This profile with its progress in its classes, by wire number.
    #[must_use]
    pub fn with_progress(mut self, progress: BTreeMap<i64, Progress>) -> Self {
        self.progress = progress;
        self
    }

    /// Its progress in the class of wire number `class`.
    #[must_use]
    pub fn progress_of(&self, class: i64) -> Progress {
        self.progress.get(&class).copied().unwrap_or_default()
    }

    /// The level of its active class, as the builder lays out the class's abilities and skin.
    #[must_use]
    pub fn level(&self) -> u64 {
        u64::from(self.progress_of(self.active_class).level)
    }

    /// This profile facing `yaw` (radians).
    #[must_use]
    pub fn facing(mut self, yaw: f32) -> Self {
        self.facing = yaw;
        self
    }

    /// This profile with `health` as its current health (`None`: the content's maximum).
    #[must_use]
    pub fn with_health(mut self, health: Option<f64>) -> Self {
        self.health = health;
        self
    }

    /// This profile owning `owned` (wire numbers) besides its active class.
    #[must_use]
    pub fn with_owned(mut self, owned: impl IntoIterator<Item = i64>) -> Self {
        for class in owned {
            if !self.owned_classes.contains(&class) {
                self.owned_classes.push(class);
            }
        }
        self
    }
}

impl fmt::Debug for PlayerProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlayerProfile")
            .field("name_chars", &self.name.chars().count())
            .field("active_class", &self.active_class)
            .field("owned_classes", &self.owned_classes.len())
            .field("position", &self.position)
            .field("facing", &self.facing)
            .field("health", &self.health.map(|_| "given"))
            .field("progress", &self.progress.len())
            .field("selected", &self.selected.len())
            .field(
                "styles",
                &self.styles.values().map(BTreeMap::len).sum::<usize>(),
            )
            .field("weapon_hidden", &self.weapon_hidden)
            .field("items", &self.inventory.items().count())
            .field(
                "modifiers",
                &self.stats.as_ref().map(|stats| stats.modifiers().len()),
            )
            .finish()
    }
}

/// The ids of a player's own entity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnIds {
    /// The player's entity id.
    pub entity: u64,
    /// Fresh ids for the entities its ability bar embeds (a built player's abilities and chosen
    /// collectables), [`super::HubEntry::embedded_entities`] of them, from troved's entity
    /// counter; where one is missing, the builder makes one from the entity id. The items it
    /// holds have the ids trove-world gave them ([`PlayerProfile::inventory`]).
    pub embedded: Vec<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_of_a_profile_leaves_the_name_out() {
        let text = format!("{:?}", PlayerProfile::new("Zqnamemarker", 3, [0.0; 3]));
        assert!(!text.contains("Zqnamemarker"), "{text}");
        assert!(text.contains("name_chars: 12"), "{text}");
    }
}

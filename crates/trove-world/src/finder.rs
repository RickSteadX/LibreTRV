//! Finding items by a few words of their name or prefab, for an admin who grants or equips them
//! (docs/gear-plan.md step 9a; `trovectl item grant`, `gear grant`, `gem grant`, `puppet act
//! equip`).
//!
//! An item matches when every word of the query is found, case aside, in its display name (the
//! language table's text of its name key, [`WorldContent::names`]), in that name with its
//! spaces as underscores, or in its prefab path. A query equal to the display name, the prefab's
//! stem or its path is an exact match. The matches go exact ones first, then those whose name
//! holds every word, then the other named ones, then the unnamed; within each by name, case
//! aside, and by path, its numbers by value (`blue_t2` before `blue_t10`).

use trove_content::tables::ItemDef;

use crate::WorldContent;
use crate::inventory::ContainerKind;

/// Which items a search looks at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ItemKind {
    /// Every item.
    #[default]
    Any,
    /// The items `gear.grant` makes: the equipment prefabs (`equipment/`) with the gear component
    /// 0x100 (the abilities' ring mods and a debug item carry it too).
    Gear,
    /// The gems: those with the gem component 0x2D2.
    Gem,
    /// The items a player equips: those with the equip component 0x82.
    Equipment,
    /// The items a player's containers hold, that a grant gives: those whose category puts them
    /// in a bag ([`ContainerKind::for_category`]), not the bar's collectables and abilities.
    Holdable,
}

impl ItemKind {
    fn takes(self, item: &ItemDef) -> bool {
        match self {
            Self::Any => true,
            Self::Gear => item.gear.is_some() && item.path.starts_with("equipment/"),
            Self::Gem => item.gem.is_some(),
            Self::Equipment => item.equip.is_some(),
            Self::Holdable => ContainerKind::for_category(&item.category) != ContainerKind::Bar,
        }
    }
}

/// An item a search found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundItem {
    /// Its prefab path.
    pub prefab: String,
    /// Its display name, when the language table has one.
    pub name: Option<String>,
    /// Its effective rarity (`trove_content::tables::item_rarity`).
    pub rarity: i64,
    /// Its item type (`trove_content::tables::item_type`), −1 for none.
    pub item_type: i64,
    /// Its category.
    pub category: String,
    /// Whether the query is its whole name, stem or path.
    pub exact: bool,
}

/// What a search found: the first matches and how many there are in all.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// The matches, exact ones first, at most the limit asked.
    pub items: Vec<FoundItem>,
    /// How many items match.
    pub total: usize,
}

impl WorldContent {
    /// The items of `kind` that `query` matches (module docs), at most `limit` of them.
    #[must_use]
    pub fn find_items(&self, query: &str, kind: ItemKind, limit: usize) -> Found {
        let query = query.trim().to_lowercase();
        let words: Vec<&str> = query.split_whitespace().collect();
        if words.is_empty() {
            return Found::default();
        }
        let mut found: Vec<(u8, String, FoundItem)> = self
            .items
            .items
            .iter()
            .filter(|item| kind.takes(item))
            .filter_map(|item| {
                let name = self.names.get(&item.name_key);
                let lower = name.map(|name| name.to_lowercase()).unwrap_or_default();
                let path = item.path.to_lowercase();
                let stem = path.rsplit('/').next().unwrap_or(&path);
                let haystack = format!("{lower} {} {path}", lower.replace(' ', "_"));
                if !words.iter().all(|word| haystack.contains(word)) {
                    return None;
                }
                let exact = query == lower || query == stem || query == path;
                // 0 exact, 1 named by the words, 2 named, 3 unnamed (module docs).
                let rank = if exact {
                    0
                } else if name.is_some() && words.iter().all(|word| lower.contains(word)) {
                    1
                } else if name.is_some() {
                    2
                } else {
                    3
                };
                Some((
                    rank,
                    lower,
                    FoundItem {
                        prefab: item.path.clone(),
                        name: name.cloned(),
                        rarity: item.effective_rarity(),
                        item_type: item.item_type,
                        category: item.category.clone(),
                        exact,
                    },
                ))
            })
            .collect();
        found.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| natural(&a.2.prefab, &b.2.prefab))
        });
        let total = found.len();
        let found: Vec<FoundItem> = found
            .into_iter()
            .take(limit)
            .map(|(_, _, item)| item)
            .collect();
        Found {
            items: found,
            total,
        }
    }
}

/// `a` against `b`, their runs of digits by value: `blue_t2` before `blue_t10`.
fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    let (mut a, mut b) = (a.as_bytes(), b.as_bytes());
    loop {
        match (a.first(), b.first()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let digits = |text: &[u8]| text.iter().take_while(|c| c.is_ascii_digit()).count();
                let (m, n) = (digits(a), digits(b));
                let (x, y) = (&a[..m], &b[..n]);
                // Without leading zeros the longer run is the larger number.
                let trim = |run: &[u8]| {
                    let zeros = run.iter().take_while(|c| **c == b'0').count();
                    run.len() - zeros
                };
                let order = trim(x)
                    .cmp(&trim(y))
                    .then_with(|| x[m - trim(x)..].cmp(&y[n - trim(y)..]));
                if order != std::cmp::Ordering::Equal {
                    return order;
                }
                (a, b) = (&a[m..], &b[n..]);
            }
            (Some(x), Some(y)) if x != y => return x.cmp(y),
            _ => (a, b) = (&a[1..], &b[1..]),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use trove_content::tables::{Equip, Gear, Gem, ItemCatalog, item_type};

    use super::*;
    use crate::{BlockCatalog, BlockKey, ClassCatalog};

    fn content() -> WorldContent {
        let gear = |path: &str, kind, key: &str| ItemDef {
            item_type: kind,
            name_key: key.into(),
            category: "Equipment".into(),
            equip: Some(Equip {
                slot_type: 4,
                modifiers: Vec::new(),
                power_rank_key: 0,
                class: -1,
            }),
            gear: Some(Gear {
                level_requirement: 0,
                upgrades: 0,
                level: 0,
                rolls: Vec::new(),
                effects: String::new(),
            }),
            ..ItemDef::new(path)
        };
        let gem = |path: &str| ItemDef {
            item_type: item_type::GEM,
            name_key: "$zq_water_gem".into(),
            gem: Some(Gem {
                tier: 1,
                colours: vec![1],
                class: -1,
                level: -1,
                pool: Vec::new(),
                more: Vec::new(),
                augments: Vec::new(),
            }),
            ..ItemDef::new(path)
        };
        let items = ItemCatalog::from_items(vec![
            gear("equipment/zq_hat_party", item_type::HAT, "$zq_hat_party"),
            gear(
                "equipment/zq_hat_party_deluxe",
                item_type::HAT,
                "$zq_hat_party_deluxe",
            ),
            gear("equipment/zq_sword", item_type::WEAPON_MELEE, "$zq_sword"),
            gem("item/gem/small/zq_blue_t10"),
            gem("item/gem/small/zq_blue_t2"),
            ItemDef::new("item/zq_potion"),
        ]);
        let names: BTreeMap<String, String> = [
            ("$zq_hat_party", "Zq Party Hat"),
            ("$zq_hat_party_deluxe", "Zq Party Hat Deluxe"),
            ("$zq_sword", "Zq Blade"),
            ("$zq_water_gem", "Zq Water Gem"),
        ]
        .into_iter()
        .map(|(key, name)| (key.to_owned(), name.to_owned()))
        .collect();
        let blocks = BlockCatalog::from_keys([BlockKey::path("placeable/block/zq_stone")]).unwrap();
        WorldContent::new(
            blocks,
            ClassCatalog::from_classes(&[trove_content::tables::ClassInfo {
                id: "zq".into(),
                display_key: None,
                display_name: None,
                is_variant: false,
            }])
            .unwrap(),
        )
        .with_items(items)
        .with_names(names)
    }

    fn prefabs(found: &Found) -> Vec<&str> {
        found
            .items
            .iter()
            .map(|item| item.prefab.as_str())
            .collect()
    }

    #[test]
    fn words_of_the_name_or_the_prefab_find_items_exact_ones_first() {
        let content = content();
        // Words of the name, in any case and order, or the name with underscores.
        let found = content.find_items("PARTY zq", ItemKind::Any, 10);
        assert_eq!(found.total, 2);
        let found = content.find_items("zq_party_hat", ItemKind::Any, 10);
        assert_eq!(found.total, 2);
        // The whole name is exact and comes first.
        let found = content.find_items("zq party hat", ItemKind::Any, 10);
        assert_eq!(
            prefabs(&found),
            ["equipment/zq_hat_party", "equipment/zq_hat_party_deluxe"]
        );
        assert!(found.items[0].exact && !found.items[1].exact);
        // The prefab's stem and path match too, the stem exactly.
        let found = content.find_items("zq_sword", ItemKind::Any, 10);
        assert_eq!(prefabs(&found), ["equipment/zq_sword"]);
        assert!(found.items[0].exact);
        assert_eq!(found.items[0].name.as_deref(), Some("Zq Blade"));
        let found = content.find_items("equipment/zq_sword", ItemKind::Any, 10);
        assert!(found.items[0].exact);
        // An item without a name is found by its prefab.
        assert_eq!(content.find_items("potion", ItemKind::Any, 10).total, 1);
        // The kinds.
        assert_eq!(content.find_items("zq", ItemKind::Gem, 10).total, 2);
        assert_eq!(content.find_items("zq", ItemKind::Gear, 10).total, 3);
        assert_eq!(content.find_items("zq", ItemKind::Equipment, 10).total, 3);
        assert_eq!(content.find_items("zq", ItemKind::Any, 10).total, 6);
        // The bar's items are none a grant gives: here, every item without a category.
        assert_eq!(content.find_items("zq", ItemKind::Holdable, 10).total, 3);
        // Exact first, then named by the words, then named, then the unnamed; numbers by value.
        assert_eq!(
            prefabs(&content.find_items("zq", ItemKind::Gem, 10)),
            ["item/gem/small/zq_blue_t2", "item/gem/small/zq_blue_t10"]
        );
        assert_eq!(
            prefabs(&content.find_items("zq", ItemKind::Any, 10)).last(),
            Some(&"item/zq_potion")
        );
        // The limit keeps the count of all.
        let found = content.find_items("zq", ItemKind::Any, 2);
        assert_eq!((found.items.len(), found.total), (2, 6));
        // Nothing for no words, or words found nowhere.
        assert_eq!(
            content.find_items("   ", ItemKind::Any, 10),
            Found::default()
        );
        assert_eq!(content.find_items("zq nothing", ItemKind::Any, 10).total, 0);
    }
}

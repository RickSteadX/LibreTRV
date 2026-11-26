//! LibreTRV's own items (data/custom_items.yaml): each is served under an install prefab no player
//! can get any more, so the client's model, icon and behaviour of that prefab carry it, with its
//! own name, description and, for a lockbox, loot tables and Karma bar.
//!
//! - [`CustomItems::apply`] writes a lockbox's loot tags and Karma step into the item catalog at
//!   load, so the lootbox book sees the custom item.
//! - Its name and description are the prefab's own keys with new text: `libretrvd` redefines them
//!   at every world entry with `WORLD_LOCALIZED_NOTICE {locale, key, text}`
//!   ([`CustomItems::notices`]), which the client takes into its string table when the locale is
//!   its own (FACT `FUN_1407f74d0`; every `$key` lookup reads that table, FACT `FUN_1407f8330`).
//!   So every screen that names it, the item held and the screens that read its prefab (the
//!   Marketplace's search and listings), shows the new text; the finder's names take it too
//!   ([`CustomItems::english_names`]).
//! - [`of`] gives `crate::trade::trade_flag` an item's own `tradable`.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use libretrv_content::tables::{ItemCatalog, lockbox_rule};
use serde::Deserialize;
use tracing::warn;

use crate::data::DataError;
use crate::lootbox::LOCKBOX_KARMA_BAR;

const CUSTOM_ITEMS_YAML: &str = include_str!("../../../data/custom_items.yaml");

/// data/custom_items.yaml, read.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomItems {
    /// The items, in file order.
    pub items: Vec<CustomItem>,
}

/// One custom item.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomItem {
    /// The install prefab it takes over.
    pub prefab: String,
    /// A short name of the item for tables and logs.
    pub key: String,
    /// Whether it trades and lists, over the prefab's flag; `None` keeps the prefab's.
    #[serde(default)]
    pub tradable: Option<bool>,
    /// Its name by client locale (`en` required).
    pub name: BTreeMap<String, String>,
    /// Its description by client locale (`en` required).
    pub description: BTreeMap<String, String>,
    /// A lockbox's tables and Karma bar.
    #[serde(default)]
    pub lootbox: Option<CustomLootbox>,
}

/// A custom lockbox's loot and Karma bar.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomLootbox {
    /// The lockbox whose loot tags it opens with.
    pub tables_of: String,
    /// The free opens that fill the Karma bar, 1 to 70.
    pub karma: i64,
}

impl CustomLootbox {
    /// What each free open adds to the Karma bar of 70: 70 / karma, rounded up (7 for 10).
    #[must_use]
    pub fn step(&self) -> i64 {
        (LOCKBOX_KARMA_BAR + self.karma - 1) / self.karma
    }
}

impl CustomItems {
    /// The data file built into the binary.
    ///
    /// # Panics
    ///
    /// Never: its test reads it.
    pub fn builtin() -> &'static Self {
        static BUILTIN: LazyLock<CustomItems> =
            LazyLock::new(|| CustomItems::parse(CUSTOM_ITEMS_YAML).expect("built-in custom items"));
        &BUILTIN
    }

    /// The data of the file's text.
    ///
    /// # Errors
    ///
    /// A [`DataError`] for a text that does not parse, an item without an `en` name or
    /// description, a key that is not lowercase ASCII letters, digits and `_`, two items of one
    /// prefab or key, or a Karma bar outside 1 to 70.
    pub fn parse(text: &str) -> Result<Self, DataError> {
        let data: Self = serde_norway::from_str(text)
            .map_err(|error| DataError(format!("custom_items.yaml: {error}")))?;
        let bad = |why: String| Err(DataError(format!("custom_items.yaml: {why}")));
        for (at, item) in data.items.iter().enumerate() {
            let key_ok = !item.key.is_empty()
                && (item.key.bytes())
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
            if !key_ok {
                return bad(format!(
                    "{}: key {:?} is not lowercase letters, digits and _",
                    item.prefab, item.key
                ));
            }
            if !item.name.contains_key("en") || !item.description.contains_key("en") {
                return bad(format!("{}: no en name or description", item.key));
            }
            let earlier = &data.items[..at];
            if earlier
                .iter()
                .any(|e| e.key == item.key || e.prefab.eq_ignore_ascii_case(&item.prefab))
            {
                return bad(format!("{}: a second item of its key or prefab", item.key));
            }
            if let Some(lootbox) = &item.lootbox
                && !(1..=LOCKBOX_KARMA_BAR).contains(&lootbox.karma)
            {
                return bad(format!(
                    "{}: karma {} is outside 1 to 70",
                    item.key, lootbox.karma
                ));
            }
        }
        Ok(data)
    }

    /// The custom item served under `prefab` (ASCII case ignored).
    #[must_use]
    pub fn get(&self, prefab: &str) -> Option<&CustomItem> {
        (self.items.iter()).find(|item| item.prefab.eq_ignore_ascii_case(prefab))
    }

    /// `catalog` with these items' lockboxes written in (module docs). An item whose prefab the
    /// catalog lacks, or whose lootbox's prefab or `tables_of` is no lockbox, is left out with a
    /// warning, and so is a rename of a key another item shares (that item would be renamed too).
    #[must_use]
    pub fn apply(&self, mut catalog: ItemCatalog) -> ItemCatalog {
        for item in &self.items {
            let tiers = match &item.lootbox {
                None => None,
                Some(lootbox) => {
                    let like = catalog.get(&lootbox.tables_of);
                    match like.and_then(|like| like.lockbox.as_ref()) {
                        Some(like) => Some((like.tiers.clone(), lootbox.step())),
                        None => {
                            warn!(item = %item.key, tables_of = %lootbox.tables_of, "a custom lootbox's tables_of is no lockbox; left out");
                            continue;
                        }
                    }
                }
            };
            let def =
                (catalog.items.iter_mut()).find(|def| def.path.eq_ignore_ascii_case(&item.prefab));
            let Some(def) = def else {
                warn!(item = %item.key, prefab = %item.prefab, "a custom item's prefab is not in the install; left out");
                continue;
            };
            if let Some((tiers, step)) = tiers {
                let Some(lockbox) = def.lockbox.as_mut() else {
                    warn!(item = %item.key, prefab = %item.prefab, "a custom lootbox's prefab is no lockbox; left out");
                    continue;
                };
                lockbox.tiers = tiers;
                let karma =
                    (lockbox.rules.iter_mut()).filter(|rule| rule.kind == lockbox_rule::KARMA);
                karma.for_each(|rule| rule.step = step);
            }
        }
        for item in &self.items {
            let Some(def) = catalog.get(&item.prefab) else {
                continue;
            };
            let keys = [&def.name_key, &def.description_key];
            let shared = (catalog.items.iter())
                .filter(|other| !other.path.eq_ignore_ascii_case(&def.path))
                .any(|other| {
                    keys.contains(&&other.name_key) || keys.contains(&&other.description_key)
                });
            if shared {
                warn!(item = %item.key, prefab = %item.prefab, "a custom item's name or description key is another item's too; its text is not sent");
            }
        }
        catalog
    }

    /// The prefab's own name and description keys of `item` in `catalog`, when the prefab is
    /// there and no other item shares them (`None` otherwise; [`CustomItems::apply`] warned).
    fn keys<'a>(item: &CustomItem, catalog: &'a ItemCatalog) -> Option<(&'a str, &'a str)> {
        let def = catalog.get(&item.prefab)?;
        let (name, text) = (def.name_key.as_str(), def.description_key.as_str());
        let shared = (catalog.items.iter())
            .filter(|other| !other.path.eq_ignore_ascii_case(&def.path))
            .any(|other| {
                [name, text]
                    .iter()
                    .any(|k| *k == other.name_key || *k == other.description_key)
            });
        (!shared && !name.is_empty() && !text.is_empty()).then_some((name, text))
    }

    /// The `(locale, key, text)` of every name and description over the prefabs' own keys in
    /// `catalog`, which redefine them on the client (module docs).
    pub fn notices<'a>(
        &'a self,
        catalog: &'a ItemCatalog,
    ) -> impl Iterator<Item = (&'a str, &'a str, &'a str)> {
        self.items.iter().flat_map(move |item| {
            let keys = Self::keys(item, catalog);
            let names = keys.into_iter().flat_map(move |(name, _)| {
                (item.name.iter()).map(move |(locale, text)| (locale.as_str(), name, text.as_str()))
            });
            let texts = keys.into_iter().flat_map(move |(_, desc)| {
                (item.description.iter())
                    .map(move |(locale, text)| (locale.as_str(), desc, text.as_str()))
            });
            names.chain(texts)
        })
    }

    /// Each item's name key in `catalog` and English name, for the finder's names.
    pub fn english_names(&self, catalog: &ItemCatalog) -> Vec<(String, String)> {
        let english = |item: &CustomItem| {
            let (name, _) = Self::keys(item, catalog)?;
            Some((name.to_owned(), item.name.get("en")?.clone()))
        };
        self.items.iter().filter_map(english).collect()
    }
}

/// The custom item served under `prefab`, from the built-in file.
#[must_use]
pub fn of(prefab: &str) -> Option<&'static CustomItem> {
    CustomItems::builtin().get(prefab)
}

#[cfg(test)]
mod tests {
    use libretrv_content::tables::{ItemDef, Lockbox, UnlockRule};

    use super::*;

    fn lockbox(path: &str, tag: &str, step: i64) -> ItemDef {
        let rule = |kind, step| UnlockRule {
            kind,
            tiers: (0, 2),
            costs: Vec::new(),
            step,
            patron: 0,
        };
        ItemDef {
            name_key: format!("${tag}_name"),
            description_key: format!("${tag}_desc"),
            lockbox: Some(Lockbox {
                rules: vec![rule(lockbox_rule::FREE, 0), rule(lockbox_rule::KARMA, step)],
                tiers: [
                    format!("{tag}_common"),
                    format!("{tag}_uncommon"),
                    format!("{tag}_rare"),
                ],
            }),
            ..ItemDef::new(path)
        }
    }

    #[test]
    fn the_libre_crate_takes_the_chaos_chests_tables_and_a_bar_of_ten() {
        let items = CustomItems::builtin();
        let crate_item = items.get("item/lootbox/holiday/sunfest_boss_2019").unwrap();
        assert_eq!(crate_item.name["en"], "Libre Crate");
        assert!(crate_item.description["en"].contains("sign of resistance"));
        let catalog = ItemCatalog::from_items(vec![
            lockbox("item/lootbox/holiday/sunfest_boss_2019", "sunfest", 7),
            lockbox("item/lootbox/chaoschest", "chaoschest", 1),
        ]);
        let catalog = items.apply(catalog);
        let def = catalog
            .get("item/lootbox/holiday/sunfest_boss_2019")
            .unwrap();
        let lockbox = def.lockbox.as_ref().unwrap();
        assert_eq!(lockbox.tiers[2], "chaoschest_rare");
        assert_eq!(lockbox.rules[1].step * 10, LOCKBOX_KARMA_BAR);
        // The chaos chest itself is untouched; every locale names and describes the crate.
        assert_eq!(
            catalog
                .get("item/lootbox/chaoschest")
                .unwrap()
                .lockbox
                .as_ref()
                .unwrap()
                .rules[1]
                .step,
            1
        );
        // Its prefab's own keys get the new texts, every locale's.
        let notices: Vec<_> = items.notices(&catalog).collect();
        assert!(notices.contains(&("en", "$sunfest_name", "Libre Crate")));
        let desc = |&(locale, key, text): &(&str, &str, &str)| {
            (locale, key) == ("en", "$sunfest_desc") && text.contains("sign of resistance")
        };
        assert!(notices.iter().any(desc));
        assert_eq!(notices.len(), 16);
        let english = items.english_names(&catalog);
        assert_eq!(
            english,
            [("$sunfest_name".to_owned(), "Libre Crate".to_owned())]
        );
        assert_eq!(crate_item.tradable, Some(true));
        // A key another item shares is not renamed.
        let mut shared = catalog.clone();
        (shared.items.iter_mut()).for_each(|def| def.name_key = "$same".into());
        assert_eq!(items.notices(&shared).count(), 0);
    }

    #[test]
    fn a_bad_file_is_refused() {
        let item = |key: &str, karma: i64| {
            format!(
                "  - {{prefab: a/{key}, key: {key}, name: {{en: A}}, description: {{en: B}}, lootbox: {{tables_of: x, karma: {karma}}}}}\n"
            )
        };
        let parse = |rows: &str| CustomItems::parse(&format!("items:\n{rows}"));
        assert!(parse(&item("ok_1", 10)).is_ok());
        assert!(parse(&item("Bad", 10)).is_err());
        assert!(parse(&item("ok", 71)).is_err());
        assert!(parse(&format!("{}{}", item("ok", 10), item("ok", 10))).is_err());
        assert!(
            parse("items:\n  - {prefab: a, key: k, name: {de: A}, description: {en: B}}\n")
                .is_err()
        );
    }
}

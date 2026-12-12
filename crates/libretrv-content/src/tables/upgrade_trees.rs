//! The upgrade trees of the upgradable items: the Geode suit's modules and the geode companions,
//! whose 0x370 names its tree (field 0) and holds the nodes unlocked (field 1).
//!
//! FACT, the 475 install: `prefabs/upgrade/trees/<name>.binfab`, its root's field 0 a string map of
//! one tree by its name (`vacuum_upgrade_tree`, `qubrik_common_upgrade_tree`), which an item's
//! 0x370 field 0 names. A node is `{0: id, 1: cost [{0: prefab, 1: count}], 2: [node], 3:
//! [children], 4, 5}`, the progression trees' form (`super::progression`); the tree's own object is
//! its root, which costs nothing and is never listed in an item's field 1: `none` atop a module's
//! chain (`vacuum_01` … `_09`, `battery_02` … `_10`), `<key>_level_01` atop a companion's
//! (`_level_02` … `_05`). Every module and companion tree is one chain (companions-eggs §2,
//! modules-suit §9). Field 2 repeats an earlier node on some module nodes (meaning UNKNOWN) and is
//! not read, nor are 4 and 5.

use std::collections::BTreeMap;

use serde::Serialize;

use super::catalog::{objects, text};
use super::progression::UPGRADE_TREES_DIR;
use super::upgrades::{Material, materials};
use crate::binfab::{self, Object, Value};
use crate::{Error, Install};

/// The upgradable item component, wire 0x370 (registry index 440; FACT exe.md §9).
pub const UPGRADABLE_COMPONENT: u64 = 0x370;

/// One node of a tree below its root.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct TreeNode {
    /// The node whose children list it; the tree's root for the first.
    pub parent: String,
    /// Field 1: what unlocking it costs.
    pub cost: Vec<Material>,
}

/// One upgrade tree (module docs).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct UpgradeTree {
    /// The root's id, held by every item of the tree.
    pub root: String,
    /// Every other node by id.
    pub nodes: BTreeMap<String, TreeNode>,
}

impl UpgradeTree {
    /// The tree whose root is `root` and whose nodes follow it as a chain, each with its cost.
    #[must_use]
    pub fn chain(root: &str, nodes: impl IntoIterator<Item = (String, Vec<Material>)>) -> Self {
        let mut parent = root.to_owned();
        let mut chain = BTreeMap::new();
        for (id, cost) in nodes {
            let node = TreeNode {
                parent: std::mem::replace(&mut parent, id.clone()),
                cost,
            };
            chain.insert(id, node);
        }
        Self {
            root: root.to_owned(),
            nodes: chain,
        }
    }

    /// Whether `node` is the next an item holding `held` may unlock: not held, and its parent the
    /// root or held. On a chain that is the one after the last held.
    #[must_use]
    pub fn is_next(&self, held: &[String], node: &str) -> bool {
        let Some(found) = self.nodes.get(node) else {
            return false;
        };
        let holds = |id: &str| held.iter().any(|held| held == id);
        !holds(node) && (found.parent == self.root || holds(&found.parent))
    }

    /// The trees of one tree file, by name; none when its root is not a map of trees.
    fn parse(data: &[u8]) -> Vec<(String, Self)> {
        let doc = binfab::parse_sections(data);
        let Some(Value::StringMap { entries, .. }) = doc.root().and_then(|root| root.get(0)) else {
            return Vec::new();
        };
        let mut trees = Vec::new();
        for (name, value) in entries {
            let Some(root) = value.as_object() else {
                continue;
            };
            let mut tree = Self {
                root: text(root, 0),
                nodes: BTreeMap::new(),
            };
            let mut stack: Vec<(&Object<'_>, String)> = objects(root, 3)
                .map(|child| (child, tree.root.clone()))
                .collect();
            while let Some((object, parent)) = stack.pop() {
                let id = text(object, 0);
                stack.extend(objects(object, 3).map(|child| (child, id.clone())));
                let node = TreeNode {
                    parent,
                    cost: materials(object, 1),
                };
                tree.nodes.entry(id).or_insert(node);
            }
            trees.push((String::from_utf8_lossy(name).into_owned(), tree));
        }
        trees
    }
}

/// Every upgrade tree of an install by name (module docs).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct UpgradeTrees {
    trees: BTreeMap<String, UpgradeTree>,
}

impl UpgradeTrees {
    /// Reads every tree of [`UPGRADE_TREES_DIR`] but the progression systems' (`progression_*`,
    /// `super::progression`'s).
    ///
    /// # Errors
    ///
    /// [`Error`] when a file cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        let pattern = format!("{UPGRADE_TREES_DIR}/*.binfab");
        let entries = install.entries(&pattern)?;
        let entries = entries.filter(|entry| !entry.name().starts_with("progression_"));
        let mut trees = BTreeMap::new();
        for (_, data) in install.scan(entries) {
            trees.extend(UpgradeTree::parse(&data?));
        }
        Ok(Self { trees })
    }

    /// Trees made elsewhere (fixtures), by name.
    #[must_use]
    pub fn from_trees(trees: impl IntoIterator<Item = (String, UpgradeTree)>) -> Self {
        Self {
            trees: trees.into_iter().collect(),
        }
    }

    /// The tree named `name`, as an item's 0x370 field 0 names it.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&UpgradeTree> {
        self.trees.get(name)
    }

    /// How many trees it holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.trees.len()
    }

    /// Whether it holds none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.trees.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tables::{MasteryTable, item_def};

    /// FACT, the install's trees as the modules and companions name them: the Vaca-matic's fourth
    /// node costs what the hub's upgrade took (OBSERVED, modules-suit §8), a companion's level 2
    /// to 5 the plan's costs, both tracks pay 50 for DiscoveryUpgradableLevel (28; OBSERVED
    /// GrantExperience (50, 28, 4, "") on 226 and 432), and the item names its tree.
    #[test]
    fn the_installs_module_and_companion_trees_when_one_is_named() {
        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            return;
        };
        let install = Install::open(root).unwrap();
        let trees = UpgradeTrees::load(&install).unwrap();
        let cost = |tree: &str, node: &str| {
            let node = &trees.get(tree).unwrap().nodes[node];
            let cost = node.cost.iter().map(|m| (m.prefab.as_str(), m.count));
            cost.collect::<Vec<_>>()
        };
        assert_eq!(
            cost("vacuum_upgrade_tree", "vacuum_04"),
            [
                ("item/crafting/ancientgears", 480),
                ("item/crafting/lunarium", 80),
                ("item/crafting/wallflowers", 60),
                ("item/currency/delve_basic", 375),
                ("item/crafting/crystal", 700),
                ("item/crafting/metamatter", 5),
            ]
        );
        let vacuum = trees.get("vacuum_upgrade_tree").unwrap();
        assert_eq!((vacuum.root.as_str(), vacuum.nodes.len()), ("none", 9));
        let held: Vec<String> = ["vacuum_01", "vacuum_02", "vacuum_03"]
            .map(Into::into)
            .into();
        assert!(vacuum.is_next(&held, "vacuum_04"));
        assert!(!vacuum.is_next(&held, "vacuum_05") && !vacuum.is_next(&held, "vacuum_03"));
        let qubrik = trees.get("qubrik_common_upgrade_tree").unwrap();
        assert_eq!(qubrik.root, "qubrik_common_level_01");
        let levels = (2..=5).map(|n| {
            cost(
                "qubrik_common_upgrade_tree",
                &format!("qubrik_common_level_0{n}"),
            )
        });
        let bonds: Vec<_> = levels.map(|c| (c[0], c[2])).collect();
        let bond = "item/crafting/bond_crystalizer";
        let crystal = "item/crafting/crystal";
        assert_eq!(
            bonds,
            [1, 2, 3, 4]
                .into_iter()
                .zip([300, 450, 600, 750])
                .map(|(b, c)| ((bond, b), (crystal, c)))
                .collect::<Vec<_>>()
        );
        let def = |path: &str| {
            let bytes = install.read(&format!("prefabs/{path}.binfab")).unwrap();
            item_def(path, &bytes).unwrap()
        };
        for item in ["abilities/discovery/vacuum", "item/companion/qubrik_common"] {
            let tree = def(item).upgrade_tree.unwrap();
            assert!(trees.get(&tree).is_some(), "{item} names {tree}");
        }
        let trove = MasteryTable::load(&install).unwrap();
        let geode = MasteryTable::load_geode(&install).unwrap();
        assert_eq!(
            (trove.points.get(&28), geode.points.get(&28)),
            (Some(&50), Some(&50))
        );
    }
}

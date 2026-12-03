//! The progression systems, `prefabs/progression/<name>.binfab`, with each one's upgrade tree
//! `prefabs/upgrade/trees/progression_<name>` and upgrades `prefabs/upgrade/upgrades/progression_<name>`
//! (FACT, the 103-457 install: `standard`, the Star Chart, `fishing`, `gearcrafting` and
//! `runecrafting`; the exe loads both folders, `FUN_140055f10`, `FUN_140818740`). One model of
//! every system, keyed by its name; what a player holds of one is libretrv-world's `progression`.
//!
//! A system's root object: f0 its name; f1 its roots `{0: node, 1: orb, 2: upgraded at creation}`
//! (INFERRED the exe's +0xF8 flag, `FUN_1405e29b0`: set on the three `standard` roots and
//! `fishing.tree`); f2 its nodes; f4 the cap on unlocked nodes and f5 the cap on held upgrades,
//! -1 for none (sysdef +0x1B8 and +0x1E8; gearcrafting's 7 is its "up to 6 nodes" text and its
//! root); f7 whether a client's `Downgrade` is allowed (sysdef +0x218, 0 in all four files); f8
//! the reset mode (sysdef +0x248: 0 a refund, 1 a reset, any other neither; `standard` 0,
//! gearcrafting and runecrafting 1, fishing 2); f9 the reset cost. The fields' offsets are FACT
//! (the system definition's reader `FUN_1408192d0`, which the loader `FUN_140818740` fills; the
//! gates `FUN_140817780` and `FUN_1405e3430` read +0x218 and +0x248). f3 and f10 to f15 are texts
//! and art; the reader names no f6.
//!
//! A node, one object or two sections: f0 its id; f2 what unlocking it costs; f3 its requirement
//! (class `progression` `{0: system, 1: node, 2: tree}`, another requirement class, or `null`); f4
//! a second requirement its upgrade asks; f10 and f11 `{0, 1: [{0: claim}]}`, the claims paid at
//! the unlock and at the upgrade; f12 the auto-unlock flag (INFERRED +0x158: 1 on every free
//! minor star and the first major stars). f7, f8 and f9 (the position) are the window's. Two
//! `standard` ids repeat; the first entry wins.
//!
//! A tree node: `{0: id, 1: cost, 2: [node], 3: [children], 4: -1, 5: 4}`, the roots the keys of
//! the root's string map f0. f2 repeats some nodes' progression requirement and is not read, nor
//! are f4 and f5. An upgrade: its kind (f0), its texts (f1), then the kind's own field 0:
//! `effects` the effect prefabs it puts on, `stats` its stat rows, `upgradeTags` its tags, `none`
//! nothing. No file names the upgrades an upgrade replaces (the exe's +0x1F0 list).

use std::collections::BTreeMap;

use serde::Serialize;

use super::catalog::{Modifier, int, objects, strings, text};
use super::recipes::Requirement;
use super::upgrades::{Material, materials};
use crate::binfab::{self, Object, Value};
use crate::{Error, Install};

/// The reset modes of a system's f8 (FACT `FUN_1405e3430`: a refund asks mode 0, a reset mode 1).
pub mod reset_mode {
    /// A `RefundSystem` is allowed: the Star Chart's.
    pub const REFUND: i64 = 0;
    /// A `ResetSystem` is allowed: gearcrafting's and runecrafting's.
    pub const RESET: i64 = 1;
}

/// The folder of the systems.
pub const PROGRESSION_DIR: &str = "prefabs/progression";
/// The folder of the upgrade trees, `progression_<name>` a system's.
pub const UPGRADE_TREES_DIR: &str = "prefabs/upgrade/trees";
/// The folder of the upgrades, `progression_<name>` a system's.
pub const UPGRADES_DIR: &str = "prefabs/upgrade/upgrades";

/// A root of a system (f1).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Root {
    /// Its node.
    pub node: String,
    /// f2: upgraded when the player's status is made and again after a refund.
    pub at_creation: bool,
}

/// A node of a system (f2), what unlocking it asks.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Node {
    /// f2: its cost.
    pub cost: Vec<Material>,
    /// f3: its requirement; `None` for `null`.
    pub requirement: Option<Requirement>,
    /// f4: what its upgrade also asks; `None` for `null`.
    pub upgrade_requirement: Option<Requirement>,
    /// f10: the claims its unlock pays.
    pub unlock_claims: Vec<String>,
    /// f11: the claims its upgrade pays.
    pub upgrade_claims: Vec<String>,
    /// f12: open without an unlock once it costs nothing and its requirement holds.
    pub auto_unlock: bool,
}

/// What an upgrade gives (module docs).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub enum Grant {
    /// `none`, or no upgrade record.
    #[default]
    Nothing,
    /// `effects`: the effect prefabs it puts on.
    Effects(Vec<String>),
    /// `stats`: its stat rows.
    Stats(Vec<Modifier>),
    /// `upgradeTags`: its tags.
    Tags(Vec<String>),
}

/// A node of the upgrade tree, what upgrading it asks and gives.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Upgrade {
    /// f1: its cost.
    pub cost: Vec<Material>,
    /// The node whose f3 holds it; `None` for a root.
    pub parent: Option<String>,
    /// The top of its parents' chain, itself for a root.
    pub root: String,
    /// f3: its children's ids, in file order.
    pub children: Vec<String>,
    /// From the upgrades file.
    pub grant: Grant,
}

/// One progression system (module docs).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ProgressionSystem {
    /// f0.
    pub name: String,
    /// f1, in file order.
    pub roots: Vec<Root>,
    /// f4: the most unlocked nodes, negative for no cap.
    pub unlock_cap: i64,
    /// f5: the most held upgrades, negative for no cap.
    pub upgrade_cap: i64,
    /// f7: whether a client's `Downgrade` is allowed.
    pub downgrade: bool,
    /// f8: the reset mode ([`reset_mode`]).
    pub reset_mode: i64,
    /// f9: what a reset or refund costs.
    pub reset_cost: Vec<Material>,
    /// f2 by id.
    pub nodes: BTreeMap<String, Node>,
    /// The upgrade tree by id, with the upgrades file's grants.
    pub upgrades: BTreeMap<String, Upgrade>,
}

impl ProgressionSystem {
    /// The roots upgraded at creation, in file order.
    pub fn creation_roots(&self) -> impl Iterator<Item = &str> {
        self.roots
            .iter()
            .filter(|root| root.at_creation)
            .map(|root| root.node.as_str())
    }

    /// Whether `node` is one of its roots.
    #[must_use]
    pub fn is_root(&self, node: &str) -> bool {
        self.roots.iter().any(|root| root.node == node)
    }

    /// Parses a system file, with its tree and upgrades files when there are any; `None` when the
    /// system's root does not parse.
    #[must_use]
    pub fn parse(system: &[u8], tree: Option<&[u8]>, upgrades: Option<&[u8]>) -> Option<Self> {
        let doc = binfab::parse_sections(system);
        let root = doc.root()?;
        let mut nodes = BTreeMap::new();
        for value in root.items(2).unwrap_or_default() {
            let Some(node) = merged(value) else { continue };
            nodes
                .entry(text(&node, 0))
                .or_insert_with(|| read_node(&node));
        }
        let mut read = Self {
            name: text(root, 0),
            roots: objects(root, 1)
                .map(|entry| Root {
                    node: text(entry, 0),
                    at_creation: int(entry, 2).is_some_and(|flag| flag != 0),
                })
                .collect(),
            unlock_cap: int(root, 4).unwrap_or(-1),
            upgrade_cap: int(root, 5).unwrap_or(-1),
            downgrade: int(root, 7).is_some_and(|flag| flag != 0),
            reset_mode: int(root, 8).unwrap_or_default(),
            reset_cost: materials(root, 9),
            nodes,
            upgrades: BTreeMap::new(),
        };
        if let Some(tree) = tree {
            read.read_tree(tree);
        }
        if let Some(upgrades) = upgrades {
            read.read_grants(upgrades);
        }
        Some(read)
    }

    /// The tree file's nodes, from its roots down.
    fn read_tree(&mut self, data: &[u8]) {
        let doc = binfab::parse_sections(data);
        let Some(Value::StringMap { entries, .. }) = doc.root().and_then(|root| root.get(0)) else {
            return;
        };
        let mut stack: Vec<(&Object<'_>, Option<String>, String)> = Vec::new();
        for (_, value) in entries {
            if let Some(object) = value.as_object() {
                stack.push((object, None, text(object, 0)));
            }
        }
        while let Some((object, parent, root)) = stack.pop() {
            let id = text(object, 0);
            let children: Vec<&Object<'_>> = objects(object, 3).collect();
            for child in &children {
                stack.push((child, Some(id.clone()), root.clone()));
            }
            let upgrade = Upgrade {
                cost: materials(object, 1),
                parent,
                root,
                children: children.iter().map(|child| text(child, 0)).collect(),
                grant: Grant::Nothing,
            };
            self.upgrades.entry(id).or_insert(upgrade);
        }
    }

    /// The upgrades file's grants, onto the tree's nodes.
    fn read_grants(&mut self, data: &[u8]) {
        let doc = binfab::parse_sections(data);
        let Some(Value::StringMap { entries, .. }) = doc.root().and_then(|root| root.get(0)) else {
            return;
        };
        for (id, value) in entries {
            let id = String::from_utf8_lossy(id);
            if let (Some(upgrade), Some(record)) = (self.upgrades.get_mut(&*id), merged(value)) {
                upgrade.grant = read_grant(&record);
            }
        }
    }
}

/// Every progression system of an install, by name.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ProgressionSystems {
    /// The systems.
    pub systems: BTreeMap<String, ProgressionSystem>,
}

impl ProgressionSystems {
    /// Reads every system of [`PROGRESSION_DIR`] with its tree and upgrades; a system whose tree or
    /// upgrades file is missing loads with no upgrades or no grants, and is logged.
    ///
    /// # Errors
    ///
    /// [`Error`] when a file cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        let mut systems = BTreeMap::new();
        let pattern = format!("{PROGRESSION_DIR}/*.binfab");
        let entries = install.entries(&pattern)?;
        for (entry, data) in install.scan(entries) {
            let data = data?;
            let stem = entry.name().trim_end_matches(".binfab");
            let companion = |dir: &str| {
                let path = format!("{dir}/progression_{stem}.binfab");
                if install.entry(&path).is_none() {
                    tracing::warn!(path, "a progression system's file is missing");
                    return Ok(None);
                }
                install.read(&path).map(Some)
            };
            let (tree, upgrades) = (companion(UPGRADE_TREES_DIR)?, companion(UPGRADES_DIR)?);
            let Some(system) =
                ProgressionSystem::parse(&data, tree.as_deref(), upgrades.as_deref())
            else {
                tracing::warn!(system = stem, "a progression system did not parse");
                continue;
            };
            systems.insert(system.name.clone(), system);
        }
        Ok(Self { systems })
    }

    /// The system named `name`.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&ProgressionSystem> {
        self.systems.get(name)
    }

    /// The effect prefabs every system's upgrades put on ([`Grant::Effects`]), each once.
    #[must_use]
    pub fn effect_paths(&self) -> std::collections::BTreeSet<&str> {
        let upgrades = self
            .systems
            .values()
            .flat_map(|system| system.upgrades.values());
        let effects = upgrades.flat_map(|upgrade| match &upgrade.grant {
            Grant::Effects(effects) => effects.as_slice(),
            _ => &[],
        });
        effects.map(String::as_str).collect()
    }

    /// How many systems it holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.systems.len()
    }

    /// Whether it holds none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.systems.is_empty()
    }
}

/// A node's fields over all its sections.
fn merged<'a>(value: &Value<'a>) -> Option<Object<'a>> {
    let sections = value.as_sections()?;
    let fields = sections
        .iter()
        .flat_map(|s| s.fields.iter().cloned())
        .collect();
    Some(Object { fields })
}

fn read_node(node: &Object<'_>) -> Node {
    let requirement = |number| {
        Requirement::read(node.get(number)?).filter(|requirement| requirement.kind != "null")
    };
    let claims = |number| {
        let record = node.get(number).and_then(Value::as_object);
        let claims = record.into_iter().flat_map(|record| objects(record, 1));
        claims.map(|claim| text(claim, 0)).collect()
    };
    Node {
        cost: materials(node, 2),
        requirement: requirement(3),
        upgrade_requirement: requirement(4),
        unlock_claims: claims(10),
        upgrade_claims: claims(11),
        auto_unlock: int(node, 12).is_some_and(|flag| flag != 0),
    }
}

/// An upgrade record: its kind, its texts, then the kind's field 0 (module docs).
fn read_grant(record: &Object<'_>) -> Grant {
    let kind = record.str(0).unwrap_or_default();
    let own = Object {
        fields: record.fields.iter().skip(2).cloned().collect(),
    };
    match kind {
        "effects" => Grant::Effects(strings(&own, 0)),
        "stats" => Grant::Stats(Modifier::read_list(&own, 0)),
        "upgradeTags" => Grant::Tags(strings(&own, 0)),
        _ => Grant::Nothing,
    }
}

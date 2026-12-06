//! What a player holds of a progression system (component 0x7E8's `ProgressionStatus`), and the
//! authority's rules for its requests, over the install's systems ([`ProgressionSystem`], one model
//! for every system by name: the Star Chart is `standard`). Pure: each request gives the status
//! after it and what the caller takes, gives back, puts on, ends and pays, or a [`Refusal`]; the
//! wire and the inventory are the host's.
//!
//! - **Creation** (FACT `FUN_1405e29b0`): a new status holds the roots flagged to be upgraded at
//!   creation, at no cost (their upgrades cost nothing and put nothing on in the install).
//! - **Open**: a node the status unlocked, a root, or one that costs nothing, carries the
//!   auto-unlock flag and whose requirement holds, taken to a fixed point (the exe auto-unlocks
//!   such children at each unlock, FACT; the derived closure is INFERRED the same while
//!   requirements only grow, and needs no stored auto unlocks).
//! - **Requirements**: `progression {0: system, 1: node, 2: tree}` holds when the node is open and
//!   the tree's upgrade (a root) is held, an empty one always; a system other than its own fails
//!   (the install names none). The sets test their children; every other class is the
//!   [`Holder`]'s: for a player in a world ([`InWorld`]) the requirements module's, an unread
//!   class failing.
//! - **Unlock** (FACT `FUN_1405e36f0`): a known node not open, below the unlock cap, its
//!   requirement met, its cost held. It takes the cost and pays its unlock claims not yet paid.
//! - **Upgrade** (FACT `FUN_1405e3840`, its helpers INFERRED): a known upgrade not held, below the
//!   upgrade cap, its node open, the node's second requirement met, its root held (unless it is
//!   the root), its tree parent held, its cost held. It takes the cost, puts its grant on and pays
//!   its node's upgrade claims not yet paid.
//! - **Downgrade** (FACT `FUN_1405e4ea0`, `FUN_1405e3c10`): a held upgrade ends with every held one
//!   under it, children first, each one's cost given back. A client's `Downgrade` is taken only
//!   when the system's f7 allows it (sysdef +0x218, FACT `FUN_140817780`), which no file of the
//!   install sets: the refund downgrades, the client does not.
//! - **Refund and reset gate** (FACT `FUN_1405e3430`, a refund asking it through
//!   `FUN_1405e35f0`): the status holds an upgrade, and the system's reset mode (f8) is the
//!   request's (0 a refund, 1 a reset) and the player holds the reset cost. The Star Chart refunds
//!   and never resets; gearcrafting and runecrafting reset and never refund; fishing (2) does
//!   neither. A status with its creation roots alone passes, and the refund then takes its cost.
//! - **Refund** (FACT `FUN_1405e4c40`): every root downgraded, the reset cost taken, then the
//!   creation roots held again; the unlocks and the claim records stay. A root held before and
//!   after is neither ended nor put on again.
//! - **Reset** (FACT `FUN_1405e5350`): the reset cost taken, every held upgrade cleared with
//!   nothing given back, then the creation roots held again; the unlocks and the claim records
//!   stay.
//!
//! A held upgrade that grants something is worn under [`crate::abilities::PROGRESSION_WORN`] and
//! its [`worn_path`] until its upgrade ends (`Registry::wear`): its effects go on as the class's
//! own, its stats under [`crate::stats::Source::Progression`] (the Depths of the Angler's boat
//! acceleration and turn rate, ours: the client reads the sheet), and its tags are the world's to
//! read ([`worn_tags`]: the Depths' catch procs, `crate::angler`).

use std::collections::{BTreeMap, BTreeSet};

use libretrv_content::tables::{
    Grant, Material, Modifier, Param, ProgressionSystem, ProgressionSystems, RecipeItem,
    Requirement, reset_mode,
};
use serde::{Deserialize, Serialize};

use crate::{Registry, SessionId};

/// The path a held upgrade `node` of `system` is worn under.
#[must_use]
pub fn worn_path(system: &str, node: &str) -> String {
    format!("{system}/{node}")
}

/// What a player's held upgrades grant that the world reads besides their worn effects
/// ([`Registry::hold`]): their tags, in small letters, which the gearcraft trees test
/// ([`crate::gearcraft::Subject`]), and the paths of every effect they grant, ready or not, such as
/// the dungeon listener the engine does not run ([`crate::gearcraft::DUNGEON_LISTENER`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Held {
    /// The tags.
    pub tags: BTreeSet<String>,
    /// The effects' paths.
    pub effects: BTreeSet<String>,
}

impl Registry {
    /// `session`'s player's upgrades now grant `held`: none at its join until the host says, a
    /// transfer's too. A player in no world is skipped.
    pub fn hold(&mut self, session: SessionId, held: Held) {
        if let Some(player) = self.player_mut(session) {
            player.held = held;
        }
    }
}

/// What the upgrade worn under `path` ([`worn_path`]) grants; `None` for a path of no upgrade or
/// one that grants nothing.
#[must_use]
pub fn worn_grant<'s>(systems: &'s ProgressionSystems, path: &str) -> Option<&'s Grant> {
    let upgrade = path.split_once('/').and_then(|(system, node)| {
        let system = systems.get(system)?;
        system.upgrades.get(node)
    });
    upgrade
        .map(|upgrade| &upgrade.grant)
        .filter(|grant| grants(grant))
}

/// Whether `grant` gives anything.
fn grants(grant: &Grant) -> bool {
    match grant {
        Grant::Effects(effects) | Grant::Tags(effects) => !effects.is_empty(),
        Grant::Stats(modifiers) => !modifiers.is_empty(),
        Grant::Nothing => false,
    }
}

/// The effect prefabs the upgrade worn under `path` ([`worn_path`]) puts on; none for a path of
/// no upgrade or one that grants no effects.
#[must_use]
pub fn worn_effects<'s>(systems: &'s ProgressionSystems, path: &str) -> &'s [String] {
    match worn_grant(systems, path) {
        Some(Grant::Effects(effects)) => effects,
        _ => &[],
    }
}

/// Whether an upgrade worn under `paths` gives `tag`, by ASCII case ([`worn_tags`] without its
/// set).
pub fn wears_tag<'p>(
    systems: &ProgressionSystems,
    paths: impl IntoIterator<Item = &'p str>,
    tag: &str,
) -> bool {
    let mut grants = paths
        .into_iter()
        .filter_map(|path| worn_grant(systems, path));
    grants.any(|grant| match grant {
        Grant::Tags(tags) => tags.iter().any(|own| own.eq_ignore_ascii_case(tag)),
        _ => false,
    })
}

/// The tags the upgrades worn under `paths` give, lower-cased.
pub fn worn_tags<'p>(
    systems: &ProgressionSystems,
    paths: impl IntoIterator<Item = &'p str>,
) -> BTreeSet<String> {
    let grants = paths
        .into_iter()
        .filter_map(|path| worn_grant(systems, path));
    let tags = grants.filter_map(|grant| match grant {
        Grant::Tags(tags) => Some(tags),
        _ => None,
    });
    tags.flatten().map(|tag| tag.to_ascii_lowercase()).collect()
}

/// The stat modifiers the upgrades worn under `paths` add, in their order.
pub fn worn_stats<'p>(
    systems: &ProgressionSystems,
    paths: impl IntoIterator<Item = &'p str>,
) -> Vec<Modifier> {
    let grants = paths
        .into_iter()
        .filter_map(|path| worn_grant(systems, path));
    let stats = grants.filter_map(|grant| match grant {
        Grant::Stats(modifiers) => Some(modifiers),
        _ => None,
    });
    stats.flatten().cloned().collect()
}

/// What the rules ask of a player besides its status.
pub trait Holder {
    /// How many of the item `prefab` (relative to `prefabs/`) it holds.
    fn count(&self, prefab: &str) -> i64;

    /// Whether it meets `requirement`, a class other than `progression` and the sets.
    fn meets(&self, requirement: &Requirement) -> bool;
}

/// A player of the registry as the rules see it: what a craft may take of its items, and the
/// requirements module's test at TRV mastery level `mastery`, `lacks` saying what of the
/// collectables it lacks ([`Registry::meets`]). A player in no world holds and meets nothing.
pub struct InWorld<'a> {
    /// The registry.
    pub registry: &'a Registry,
    /// The player's session.
    pub session: SessionId,
    /// What of the collectables it lacks, as [`crate::CraftRequest::lacks`] says.
    pub lacks: &'a dyn Fn(&RecipeItem) -> Option<bool>,
    /// Which tags it holds, as [`crate::CraftRequest::tagged`] says.
    pub tagged: &'a dyn Fn(&str) -> bool,
    /// Its TRV mastery level.
    pub mastery: u32,
}

impl Holder for InWorld<'_> {
    fn count(&self, prefab: &str) -> i64 {
        let inventory = self.registry.inventory(self.session);
        let count = inventory.map_or(0, |inventory| inventory.crafting_count(prefab));
        i64::try_from(count).unwrap_or(i64::MAX)
    }

    fn meets(&self, requirement: &Requirement) -> bool {
        let requirements = std::slice::from_ref(requirement);
        // No objective of the host's record is known here: a node asking one stays shut, as
        // before.
        let completed = |_: &str| false;
        let tests = (self.lacks, &completed as &dyn Fn(&str) -> bool, self.tagged);
        (self.registry).meets(self.session, requirements, tests, self.mastery)
    }
}

/// A player's status in one system, as 0x7E8 f1 holds it by system name (FACT form; the field
/// order INFERRED from the offsets): f0 the upgrades, f1 the unlocked nodes, f2 and f3 the
/// (upgrade, claim) and (node, claim) pairs paid.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    /// The upgrades held, in the order taken.
    pub upgrades: Vec<String>,
    /// The nodes unlocked by a request, in order.
    pub unlocked: Vec<String>,
    /// The (upgrade, claim) pairs paid.
    pub upgrade_claims: Vec<(String, String)>,
    /// The (node, claim) pairs paid.
    pub unlock_claims: Vec<(String, String)>,
}

/// Why a request changes nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The system has no such node or upgrade.
    Unknown,
    /// An unlock of a node already open.
    Open,
    /// The unlocked nodes are at the system's cap.
    UnlockCap,
    /// Its requirement, or its upgrade's second one, fails.
    Requirement,
    /// The player lacks its cost.
    Cost,
    /// An upgrade of a node not open.
    Closed,
    /// An upgrade already held.
    Held,
    /// The held upgrades are at the system's cap.
    UpgradeCap,
    /// Its root is not held.
    Root,
    /// Its tree parent is not held.
    Parent,
    /// A downgrade of an upgrade not held.
    NotHeld,
    /// A client's `Downgrade` the system does not allow (its f7).
    Downgrade,
    /// A `RefundSystem` or `ResetSystem` the system's reset mode (its f8) does not allow.
    Reset,
    /// A refund or a reset of a status that holds no upgrade.
    Nothing,
}

/// What an accepted request does.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Change {
    /// The status after it.
    pub status: Status,
    /// The items to take.
    pub take: Vec<Material>,
    /// The items to give back, one entry an item.
    pub give: Vec<Material>,
    /// The upgrades whose grants go on.
    pub wear: Vec<String>,
    /// The upgrades whose grants end.
    pub end: Vec<String>,
    /// The claims to pay.
    pub pay: Vec<String>,
}

impl Status {
    /// A new status of `system`: its creation roots held.
    #[must_use]
    pub fn new(system: &ProgressionSystem) -> Self {
        Self {
            upgrades: system.creation_roots().map(str::to_owned).collect(),
            ..Self::default()
        }
    }

    /// Whether it holds the upgrade `id`.
    #[must_use]
    pub fn holds(&self, id: &str) -> bool {
        self.upgrades.iter().any(|held| held == id)
    }

    /// The paths its held upgrades of `system` that grant something are worn under
    /// ([`worn_path`]).
    #[must_use]
    pub fn worn(&self, system: &ProgressionSystem) -> Vec<String> {
        let effects = |id: &&String| {
            let grant = system.upgrades.get(id.as_str());
            grant.is_some_and(|upgrade| grants(&upgrade.grant))
        };
        let held = self.upgrades.iter().filter(effects);
        held.map(|id| worn_path(&system.name, id)).collect()
    }

    /// Its open nodes of `system` as 0x7E8 f1 lists them: those it unlocked in order, then the
    /// others open (roots and free ones) by id.
    #[must_use]
    pub fn shown_open(&self, system: &ProgressionSystem, holder: &dyn Holder) -> Vec<String> {
        let mut open = self.open(system, holder);
        let mut shown: Vec<String> = Vec::new();
        for id in &self.unlocked {
            if open.remove(id.as_str()) {
                shown.push(id.clone());
            }
        }
        shown.extend(open.into_iter().map(str::to_owned));
        shown
    }

    /// The nodes of `system` open to it.
    #[must_use]
    pub fn open<'s>(
        &self,
        system: &'s ProgressionSystem,
        holder: &dyn Holder,
    ) -> BTreeSet<&'s str> {
        let nodes = system.nodes.keys().map(String::as_str);
        let given = |id: &&str| system.is_root(id) || self.unlocked.iter().any(|u| u == id);
        let mut open: BTreeSet<&str> = nodes.filter(given).collect();
        loop {
            let free = system.nodes.iter().filter(|(id, node)| {
                !open.contains(id.as_str())
                    && node.cost.is_empty()
                    && node.auto_unlock
                    && self.passes(system, node.requirement.as_ref(), &open, holder)
            });
            let free: Vec<&str> = free.map(|(id, _)| id.as_str()).collect();
            if free.is_empty() {
                return open;
            }
            open.extend(free);
        }
    }

    /// An `UnlockNode` of `id`.
    ///
    /// # Errors
    ///
    /// The [`Refusal`] when it is refused.
    pub fn unlock(
        &self,
        system: &ProgressionSystem,
        id: &str,
        holder: &dyn Holder,
    ) -> Result<Change, Refusal> {
        let node = system.nodes.get(id).ok_or(Refusal::Unknown)?;
        let open = self.open(system, holder);
        if open.contains(id) {
            return Err(Refusal::Open);
        }
        if at_cap(system.unlock_cap, self.unlocked.len()) {
            return Err(Refusal::UnlockCap);
        }
        if !self.passes(system, node.requirement.as_ref(), &open, holder) {
            return Err(Refusal::Requirement);
        }
        if !affords(holder, &node.cost) {
            return Err(Refusal::Cost);
        }
        let mut status = self.clone();
        status.unlocked.push(id.to_owned());
        let pay = unpaid(&mut status.unlock_claims, id, &node.unlock_claims);
        Ok(Change {
            status,
            take: node.cost.clone(),
            pay,
            ..Change::default()
        })
    }

    /// An `Upgrade` of `id`.
    ///
    /// # Errors
    ///
    /// The [`Refusal`] when it is refused.
    pub fn upgrade(
        &self,
        system: &ProgressionSystem,
        id: &str,
        holder: &dyn Holder,
    ) -> Result<Change, Refusal> {
        let upgrade = system.upgrades.get(id).ok_or(Refusal::Unknown)?;
        if self.holds(id) {
            return Err(Refusal::Held);
        }
        if at_cap(system.upgrade_cap, self.upgrades.len()) {
            return Err(Refusal::UpgradeCap);
        }
        let open = self.open(system, holder);
        let node = system.nodes.get(id).filter(|_| open.contains(id));
        let node = node.ok_or(Refusal::Closed)?;
        if !self.passes(system, node.upgrade_requirement.as_ref(), &open, holder) {
            return Err(Refusal::Requirement);
        }
        if upgrade.root != id && !self.holds(&upgrade.root) {
            return Err(Refusal::Root);
        }
        if upgrade
            .parent
            .as_ref()
            .is_some_and(|parent| !self.holds(parent))
        {
            return Err(Refusal::Parent);
        }
        if !affords(holder, &upgrade.cost) {
            return Err(Refusal::Cost);
        }
        let mut status = self.clone();
        status.upgrades.push(id.to_owned());
        let pay = unpaid(&mut status.upgrade_claims, id, &node.upgrade_claims);
        Ok(Change {
            status,
            take: upgrade.cost.clone(),
            wear: vec![id.to_owned()],
            pay,
            ..Change::default()
        })
    }

    /// The authority's forced downgrade of `id`: it and every held upgrade under it end, their
    /// costs given back.
    ///
    /// # Errors
    ///
    /// [`Refusal::NotHeld`] when it does not hold `id`.
    pub fn downgrade(&self, system: &ProgressionSystem, id: &str) -> Result<Change, Refusal> {
        if !self.holds(id) {
            return Err(Refusal::NotHeld);
        }
        let mut change = Change::default();
        let mut status = self.clone();
        status.end_under(system, id, &mut change);
        change.status = status;
        Ok(change)
    }

    /// A client's `Downgrade` of `id`: the authority's ([`Status::downgrade`]) when the system's
    /// f7 allows it (module docs).
    ///
    /// # Errors
    ///
    /// [`Refusal::Downgrade`] when the system does not allow it, else as [`Status::downgrade`].
    pub fn client_downgrade(
        &self,
        system: &ProgressionSystem,
        id: &str,
    ) -> Result<Change, Refusal> {
        if !system.downgrade {
            return Err(Refusal::Downgrade);
        }
        self.downgrade(system, id)
    }

    /// A `ResetSystem` (module docs): the held upgrades cleared with nothing given back, the
    /// creation roots held again.
    ///
    /// # Errors
    ///
    /// [`Refusal::Reset`] when the system's reset mode is not [`reset_mode::RESET`],
    /// [`Refusal::Nothing`] when the status holds no upgrade, [`Refusal::Cost`] when the player
    /// lacks the reset cost.
    pub fn reset(
        &self,
        system: &ProgressionSystem,
        holder: &dyn Holder,
    ) -> Result<Change, Refusal> {
        self.gate(system, reset_mode::RESET, holder)?;
        let roots: Vec<String> = system.creation_roots().map(str::to_owned).collect();
        let mut status = self.clone();
        let ended = self
            .upgrades
            .iter()
            .rev()
            .filter(|held| !roots.contains(held));
        let change = Change {
            end: ended.cloned().collect(),
            wear: roots
                .iter()
                .filter(|root| !self.holds(root))
                .cloned()
                .collect(),
            take: system.reset_cost.clone(),
            ..Change::default()
        };
        status.upgrades = roots;
        Ok(Change { status, ..change })
    }

    /// A `RefundSystem` (module docs); the request's `free` flag is not the client's to set.
    ///
    /// # Errors
    ///
    /// [`Refusal::Reset`] when the system's reset mode is not [`reset_mode::REFUND`],
    /// [`Refusal::Nothing`] when the status holds no upgrade, [`Refusal::Cost`] when the player
    /// lacks the reset cost.
    pub fn refund(
        &self,
        system: &ProgressionSystem,
        holder: &dyn Holder,
    ) -> Result<Change, Refusal> {
        self.gate(system, reset_mode::REFUND, holder)?;
        let mut change = Change::default();
        let mut status = self.clone();
        for root in &system.roots {
            status.end_under(system, &root.node, &mut change);
        }
        // An upgrade under no root (none the gate lets in) ends with nothing back.
        change.end.append(&mut status.upgrades);
        status.upgrades = system.creation_roots().map(str::to_owned).collect();
        change.end.retain(|ended| !status.holds(ended));
        change.wear = status
            .upgrades
            .iter()
            .filter(|root| !self.holds(root))
            .cloned()
            .collect();
        change.take = system.reset_cost.clone();
        change.status = status;
        Ok(change)
    }

    /// The gate of a refund or a reset, `mode` the request's (module docs; FACT `FUN_1405e3430`).
    ///
    /// # Errors
    ///
    /// [`Refusal::Reset`] when the system's reset mode is another, [`Refusal::Nothing`] when the
    /// status holds no upgrade, [`Refusal::Cost`] when the player lacks the reset cost.
    fn gate(
        &self,
        system: &ProgressionSystem,
        mode: i64,
        holder: &dyn Holder,
    ) -> Result<(), Refusal> {
        if system.reset_mode != mode {
            return Err(Refusal::Reset);
        }
        if self.upgrades.is_empty() {
            return Err(Refusal::Nothing);
        }
        if !affords(holder, &system.reset_cost) {
            return Err(Refusal::Cost);
        }
        Ok(())
    }

    /// Drops the ids `system` does not hold (a stored status of an older install); how many went.
    pub fn retain_known(&mut self, system: &ProgressionSystem) -> usize {
        let len = |status: &Self| {
            status.upgrades.len()
                + status.unlocked.len()
                + status.upgrade_claims.len()
                + status.unlock_claims.len()
        };
        let before = len(self);
        let upgrade = |id: &String| system.upgrades.contains_key(id);
        let node = |id: &String| system.nodes.contains_key(id);
        self.upgrades.retain(upgrade);
        self.unlocked.retain(node);
        self.upgrade_claims.retain(|(id, _)| upgrade(id));
        self.unlock_claims.retain(|(id, _)| node(id));
        before - len(self)
    }

    /// Ends `id` and the held upgrades under it, children first, giving their costs back.
    fn end_under(&mut self, system: &ProgressionSystem, id: &str, change: &mut Change) {
        if !self.holds(id) {
            return;
        }
        if let Some(upgrade) = system.upgrades.get(id) {
            for child in &upgrade.children {
                self.end_under(system, child, change);
            }
            for cost in upgrade.cost.iter().filter(|cost| cost.count > 0) {
                match change
                    .give
                    .iter_mut()
                    .find(|given| given.prefab == cost.prefab)
                {
                    Some(given) => given.count += cost.count,
                    None => change.give.push(cost.clone()),
                }
            }
        }
        self.upgrades.retain(|held| held != id);
        change.end.push(id.to_owned());
    }

    /// Whether `requirement` holds, `open` the open nodes; `None` always holds.
    fn passes(
        &self,
        system: &ProgressionSystem,
        requirement: Option<&Requirement>,
        open: &BTreeSet<&str>,
        holder: &dyn Holder,
    ) -> bool {
        let Some(requirement) = requirement else {
            return true;
        };
        let mut children = requirement.children.iter();
        let mut passes = |child| self.passes(system, Some(child), open, holder);
        match requirement.kind.as_str() {
            "progression" => {
                let text = |at| match requirement.param(at) {
                    Some(Param::Text(text)) => text.as_str(),
                    _ => "",
                };
                text(0) == system.name
                    && (text(1).is_empty() || open.contains(text(1)))
                    && (text(2).is_empty() || self.holds(text(2)))
            }
            "setall" | "all" => children.all(passes),
            "setany" => children.any(passes),
            "setnone" => !children.any(&mut passes),
            _ => holder.meets(requirement),
        }
    }
}

/// Whether a cap of `cap` (negative: none) is reached at `count`.
fn at_cap(cap: i64, count: usize) -> bool {
    cap >= 0 && i64::try_from(count).unwrap_or(i64::MAX) >= cap
}

/// Whether `holder` holds every item of `cost`, an item's entries summed.
fn affords(holder: &dyn Holder, cost: &[Material]) -> bool {
    let mut needed: BTreeMap<&str, i64> = BTreeMap::new();
    for material in cost {
        *needed.entry(&material.prefab).or_default() += material.count.max(0);
    }
    needed
        .into_iter()
        .all(|(prefab, count)| holder.count(prefab) >= count)
}

/// The claims of `id` not in `paid`, recorded there.
fn unpaid(paid: &mut Vec<(String, String)>, id: &str, claims: &[String]) -> Vec<String> {
    let mut pay = Vec::new();
    for claim in claims {
        if !paid.iter().any(|(at, done)| at == id && done == claim) {
            paid.push((id.to_owned(), claim.clone()));
            pay.push(claim.clone());
        }
    }
    pay
}

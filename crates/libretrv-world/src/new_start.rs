//! The official new-account start (data/new_account.yaml, from the new-account capture of
//! 2026-11-28 on client 103-473) and the marker of the accounts made under it.
//!
//! An account is put on the start at its fresh seed: the first time the registry loads its items
//! while it holds no item, no owned class and no imported profile row ([`is_fresh`]). The registry
//! then writes [`START_KEY`], the start's version (`"103-473"`), into its `profile_meta` extra
//! ([`crate::Registry::on_new_start`], once [`crate::Registry::set_new_start`] gave it one), and
//! from then on every default that depends on the start reads the marker: bags of
//! [`NewStart::bag`] slots, more with each expansion ([`BAG_SLOTS_KEY`]), a build bag of
//! [`NewStart::build`], the start's items. A start with a starter build
//! ([`NewStart::cornerstone`]) writes it into the account's slot [`STARTER_SLOT`] in the marker's
//! transaction, unless the slot has a revision already.
//!
//! An account without the marker keeps the older start: 150-slot bags, a 55-slot build bag, every
//! chest open and the host's starter items. Accounts that existed before the start are never
//! rewritten; a profile reset (`libretrv_store::Profiles::reset`) removes the marker with the
//! rest, so the account's next load is a fresh seed again.
//!
//! **Reading the marker**: [`is_new_start`] (or [`start_of`] for the version), from anywhere that
//! holds the store. A join writes it before anything else of the join reads the store
//! (`Registry::join`; trvd's host first thing in its join), so every read during and after an
//! account's first join sees it; before that first join (at the login) a brand-new account has
//! no marker yet and [`is_fresh`] tells it apart.

use std::sync::LazyLock;

use libretrv_store::{AccountId, CLASS_COLLECTION, Store, StoreError};
use serde::Deserialize;
use serde_json::Value;

use crate::cornerstone_file::LotBuild;
use crate::data::DataError;
use crate::inventory::{Container, ContainerKind, Inventory};
use crate::loot::ItemStack;

/// The key of `profile_meta`'s extra that marks an account made under the start: its version.
pub const START_KEY: &str = "start";

/// The key of `profile_meta`'s extra holding an account's bag size once an expansion grew it
/// ([`NewStart::expanded`]); without it the bags are [`NewStart::bag`].
pub const BAG_SLOTS_KEY: &str = "bag_slots";

/// The version of the start `account` was made under, from its marker; `None` for an account
/// made before the start (or before its first load).
///
/// # Errors
///
/// [`StoreError`] when the store cannot be read or the account does not exist.
pub fn start_of(store: &mut Store, account: AccountId) -> Result<Option<String>, StoreError> {
    let extra = store
        .profile()
        .load(account)?
        .meta
        .and_then(|m| m.value.extra);
    let start = extra.as_ref().and_then(|extra| extra.get(START_KEY));
    Ok(start.and_then(Value::as_str).map(str::to_owned))
}

/// Whether `account` was made under the start ([`start_of`]).
///
/// # Errors
///
/// As [`start_of`].
pub fn is_new_start(store: &mut Store, account: AccountId) -> Result<bool, StoreError> {
    Ok(start_of(store, account)?.is_some())
}

/// Whether `account` holds nothing a start would change: no stored item, no owned class and no
/// imported profile row (characters, inventory). Its unsaved items must be written first. Before
/// its first load (at its login, say) an account that [`is_fresh`] is one its first load puts on
/// the start, when the registry has one.
///
/// # Errors
///
/// As [`start_of`].
pub fn is_fresh(store: &mut Store, account: AccountId) -> Result<bool, StoreError> {
    let profile = store.profile().load(account)?;
    let classes = (profile.collections.iter()).any(|row| row.value.kind == CLASS_COLLECTION);
    Ok(profile.items.is_empty()
        && profile.characters.is_empty()
        && profile.inventory.is_empty()
        && !classes)
}

/// The start: what an account made under it holds at its fresh seed and how big its containers
/// are (module docs).
#[derive(Clone, Debug, PartialEq)]
pub struct NewStart {
    /// The version its marker names.
    pub version: String,
    /// The slots of the bag and the geode bag before any expansion.
    pub bag: usize,
    /// The slots of the build bag.
    pub build: usize,
    /// The slots one expansion adds to the bag and the geode bag.
    pub step: usize,
    /// The most slots the bag and the geode bag get.
    pub max: usize,
    /// Whether each personal chest, in [`ContainerKind::PERSONAL_CHESTS`] order, is open.
    pub chests_open: [bool; 6],
    /// What the account holds at its fresh seed, each stack in its slot.
    pub starter: Vec<(ContainerKind, usize, ItemStack)>,
    /// Whether accounts on the start begin in the tutorial, which gives them what the host holds
    /// for the others until it runs (trvd's `world.tutorial`: the starter mount, magrider and
    /// fishing pole). False in data/new_account.yaml's.
    pub tutorial: bool,
    /// The build slot [`STARTER_SLOT`] of an account on the start holds from its fresh seed, as
    /// its first revision (trvd's `world.starter_cornerstone`, OBSERVED a starter hut): its
    /// first claim raises it. None in data/new_account.yaml's.
    pub cornerstone: Option<LotBuild>,
}

/// The cornerstone slot a fresh account's starter build goes in ([`NewStart::cornerstone`]): the
/// slot selected at the start (OBSERVED, 0x96 f2 0 at all 10 entries).
pub const STARTER_SLOT: u8 = 0;

const NEW_ACCOUNT_YAML: &str = include_str!("../../../data/new_account.yaml");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    version: String,
    bag: Slots,
    build: Slots,
    expansion: Expansion,
    personal_chests: Chests,
    starter: Vec<Stack>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Slots {
    slots: usize,
    #[serde(rename = "src")]
    _src: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Expansion {
    step: usize,
    max: usize,
    #[serde(rename = "src")]
    _src: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Chests {
    open: [bool; 6],
    #[serde(rename = "src")]
    _src: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Stack {
    container: Holder,
    at: usize,
    item: String,
    count: u32,
    #[serde(rename = "src")]
    _src: String,
}

/// The containers a starter stack may name.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Holder {
    Bag,
    Build,
    Currency,
    Discovery,
    Geode,
}

impl Holder {
    fn kind(self) -> ContainerKind {
        match self {
            Self::Bag => ContainerKind::Adventure,
            Self::Build => ContainerKind::Build,
            Self::Currency => ContainerKind::Currency,
            Self::Discovery => ContainerKind::Discovery,
            Self::Geode => ContainerKind::Geode,
        }
    }
}

impl NewStart {
    /// The start of data/new_account.yaml, built into the binary.
    ///
    /// # Panics
    ///
    /// Never: its test reads it.
    pub fn builtin() -> &'static Self {
        static BUILTIN: LazyLock<NewStart> =
            LazyLock::new(|| NewStart::parse(NEW_ACCOUNT_YAML).expect("built-in new account"));
        &BUILTIN
    }

    /// The start of the file's text.
    ///
    /// # Errors
    ///
    /// A [`DataError`] for a text that does not parse, bags past their largest size or an
    /// expansion of no slots, an empty or zero-count stack, or one outside its container.
    pub fn parse(text: &str) -> Result<Self, DataError> {
        let file: File = serde_norway::from_str(text)
            .map_err(|error| DataError(format!("new_account.yaml: {error}")))?;
        let start = Self {
            version: file.version,
            bag: file.bag.slots,
            build: file.build.slots,
            step: file.expansion.step,
            max: file.expansion.max,
            chests_open: file.personal_chests.open,
            starter: (file.starter.into_iter())
                .map(|stack| {
                    let kind = stack.container.kind();
                    (kind, stack.at, ItemStack::new(stack.item, stack.count))
                })
                .collect(),
            tutorial: false,
            cornerstone: None,
        };
        let laid = start.lay_out(Inventory::new(), start.bag);
        let outside = start.starter.iter().any(|(kind, at, stack)| {
            stack.count == 0
                || stack.prefab.is_empty()
                || laid.container(*kind).is_none_or(|held| *at >= held.len())
        });
        let refused = [
            (start.version.is_empty(), "version is empty"),
            (start.step == 0, "expansion.step is 0"),
            (
                start.bag == 0 || start.bag > start.max || start.build == 0,
                "a bag of no slots, or above expansion.max",
            ),
            (
                start.max > ContainerKind::Adventure.default_size(),
                "expansion.max is above the bag's 150",
            ),
            (
                outside,
                "a starter stack of nothing, or outside its container",
            ),
        ];
        match refused.into_iter().find(|(refused, _)| *refused) {
            Some((_, why)) => Err(DataError(format!("new_account.yaml: {why}"))),
            None => Ok(start),
        }
    }

    /// This start holding `more` at its fresh seed too, after its own stacks (trvd: the starter
    /// class's weapon).
    #[must_use]
    pub fn with_starter(
        mut self,
        more: impl IntoIterator<Item = (ContainerKind, usize, ItemStack)>,
    ) -> Self {
        self.starter.extend(more);
        self
    }

    /// This start's stacks, `keep` those to hold (trvd: the items its install has).
    #[must_use]
    pub fn keeping(mut self, keep: impl Fn(&ItemStack) -> bool) -> Self {
        self.starter.retain(|(_, _, stack)| keep(stack));
        self
    }

    /// `layout` as an account of the start whose bags hold `bag` slots has it: the bag and the
    /// geode bag of `bag` slots, the build bag of [`NewStart::build`], each personal chest open
    /// or not as [`NewStart::chests_open`] says, the other containers as they were. The three
    /// bags it sizes start empty.
    #[must_use]
    pub fn lay_out(&self, mut layout: Inventory, bag: usize) -> Inventory {
        let sizes = [
            (ContainerKind::Adventure, bag),
            (ContainerKind::Geode, bag),
            (ContainerKind::Build, self.build),
        ];
        for (kind, size) in sizes {
            let open = layout.container(kind).is_none_or(Container::is_open);
            let mut sized = Container::new(kind, size);
            sized.set_open(open);
            layout = layout.with(sized);
        }
        for (kind, open) in ContainerKind::PERSONAL_CHESTS
            .into_iter()
            .zip(self.chests_open)
        {
            if let Some(chest) = layout.container_mut(kind) {
                chest.set_open(open);
            }
        }
        layout
    }

    /// The bag size an account's `extra` records ([`BAG_SLOTS_KEY`]), within [`NewStart::bag`]
    /// and [`NewStart::max`]; [`NewStart::bag`] without one.
    #[must_use]
    pub fn bag_slots(&self, extra: Option<&Value>) -> usize {
        let stored = extra.and_then(|extra| extra.get(BAG_SLOTS_KEY));
        let stored = stored
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok());
        stored.unwrap_or(self.bag).clamp(self.bag, self.max)
    }

    /// The bag size after `count` expansions of bags of `bag` slots, at most [`NewStart::max`];
    /// `None` when they are that big already.
    #[must_use]
    pub fn expanded(&self, bag: usize, count: u32) -> Option<usize> {
        let added = self
            .step
            .saturating_mul(usize::try_from(count).unwrap_or(usize::MAX));
        let grown = bag.saturating_add(added).min(self.max);
        (grown > bag).then_some(grown)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_builtin_start_is_the_captured_one() {
        let start = NewStart::builtin();
        assert_eq!(
            (start.version.as_str(), start.bag, start.build),
            ("103-473", 45, 45)
        );
        let laid = start.lay_out(Inventory::new(), start.bag_slots(None));
        let size = |kind| laid.container(kind).unwrap().len();
        let sizes = [
            ContainerKind::Adventure,
            ContainerKind::Geode,
            ContainerKind::Build,
        ];
        assert_eq!(sizes.map(size), [45, 45, 45]);
        let grey = &start.starter[0];
        assert_eq!(
            (grey.0, grey.1, grey.2.prefab.as_str(), grey.2.count),
            (ContainerKind::Build, 0, "placeable/block/primal/grey", 900)
        );
        assert_eq!(start.expanded(45, 1), Some(50));
        assert_eq!(start.expanded(148, 1), Some(150));
        assert_eq!(start.expanded(150, 1), None);
    }
}

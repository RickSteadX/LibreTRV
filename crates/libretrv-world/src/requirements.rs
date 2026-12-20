//! Requirements: what a player must meet to craft a recipe (its field 10), to use a station and
//! to learn a tome (their interaction requirements, component 0x1DE).

use std::cell::Cell;
use std::collections::BTreeSet;
use std::sync::Mutex;

use libretrv_content::tables::{Collectable, Param, RecipeItem, Requirement, recipe_item_type};
use tracing::debug;

use crate::clubs::{Permission, Rank, Standing};
use crate::content::WorldContent;
use crate::instance::Player;
use crate::worlds::ZoneRecipe;

/// The permission bits of a world's default permission record.
const DEFAULT_PERMISSIONS: i64 = 0x107;

/// A player as its requirements are tested.
pub(crate) struct Subject<'a> {
    pub(crate) player: &'a Player,
    pub(crate) content: &'a WorldContent,
    pub(crate) class: i64,
    /// The zone it stands in, in an adventure world.
    pub(crate) zone: Option<&'a ZoneRecipe>,
    /// The type of the world it is in ([`crate::converters`]' table).
    pub(crate) world: i64,
    /// What of the collectables it lacks, as the host says ([`crate::CraftRequest::lacks`]).
    pub(crate) lacks: &'a dyn Fn(&RecipeItem) -> Option<bool>,
    /// Whether it completed an objective, as the host says ([`crate::CraftRequest::completed`]).
    pub(crate) completed: &'a dyn Fn(&str) -> bool,
    /// Whether it holds a tag, as the host says ([`crate::CraftRequest::tagged`]).
    pub(crate) tagged: &'a dyn Fn(&str) -> bool,
    /// Its TRV mastery level, the host's.
    pub(crate) mastery: u32,
    /// Its place in the club of the club's world it is in; `None` in any other world.
    pub(crate) club: Option<Standing>,
    /// Whether the club of the club's world it is in has a fixture placed and paid, by prefab;
    /// false in any other world.
    pub(crate) fixture_active: &'a dyn Fn(&str) -> bool,
    /// The titles it owns and wears, as the host says.
    pub(crate) titles: &'a HeldTitles,
    /// A node of a type this file does not test, as the host tests it; `None` when it does not.
    pub(crate) host: &'a dyn Fn(&Requirement) -> Option<bool>,
    /// The station of the craft it asks for, which a `recipe` node with field 1 tests; `None`
    /// outside a craft and for a craft without one.
    pub(crate) station: Option<StationSubject<'a>>,
}

/// A craft's station as a `recipe` requirement tests it: whether it holds a tag,
/// of its own (0xD4) or of an effect it holds, and the zone it stands in.
pub(crate) struct StationSubject<'a> {
    pub(crate) tagged: &'a dyn Fn(&str) -> bool,
    pub(crate) zone: Option<&'a ZoneRecipe>,
}

impl StationSubject<'_> {
    /// Whether it meets `node`: the sets, `tags` and `zonetag`; any other type fails closed.
    fn meets(&self, node: &Requirement) -> bool {
        let mut children = node.children.iter();
        match node.kind.as_str() {
            "setall" | "all" => children.all(|child| self.meets(child)),
            "setany" => children.any(|child| self.meets(child)),
            "setnone" => !children.any(|child| self.meets(child)),
            "tags" => tagged(node, self.tagged),
            "zonetag" => zone_tagged(node, self.zone),
            _ => unknown(node),
        }
    }
}

/// The titles a player's account owns and those it wears, by id, as the host keeps them
/// ([`crate::Registry::set_titles`]): what `hastitle` and `hastitleequipped` test.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeldTitles {
    /// The titles it owns.
    pub owned: BTreeSet<String>,
    /// The titles it wears, prefix and suffix.
    pub worn: BTreeSet<String>,
}

/// The titles of an account the host told nothing of: none.
pub(crate) static NO_TITLES: HeldTitles = HeldTitles {
    owned: BTreeSet::new(),
    worn: BTreeSet::new(),
};

thread_local! {
    /// Whether a test since [`Subject::decides`] began met a node trvd does not test.
    static UNSURE: Cell<bool> = const { Cell::new(false) };
}

impl Subject<'_> {
    /// Whether it meets every one of `requirements`, as far as trvd can tell: `None` when the
    /// answer rests on a node it does not test.
    pub(crate) fn decides(&self, requirements: &[Requirement]) -> Option<bool> {
        UNSURE.with(|unsure| unsure.set(false));
        let meets = self.meets_all(requirements);
        (!UNSURE.with(Cell::get)).then_some(meets)
    }

    /// Whether it meets every one of `requirements`.
    pub(crate) fn meets_all(&self, requirements: &[Requirement]) -> bool {
        requirements.iter().all(|node| self.meets(node))
    }

    /// Whether it meets `node`.
    pub(crate) fn meets(&self, node: &Requirement) -> bool {
        let mut children = node.children.iter();
        match node.kind.as_str() {
            "setall" | "all" => children.all(|child| self.meets(child)),
            "setany" => children.any(|child| self.meets(child)),
            "setnone" => !children.any(|child| self.meets(child)),
            "recipe" => {
                let (player, station) = (flag(node, 0), flag(node, 1));
                let by_station = |station: &StationSubject<'_>| {
                    node.children.iter().all(|child| station.meets(child))
                };
                (player || station)
                    && (!player || children.all(|child| self.meets(child)))
                    && (!station || self.station.as_ref().is_some_and(by_station))
            }
            "activeclass" => {
                matches!(node.param(0), Some(Param::Ints(classes)) if classes.contains(&self.class))
            }
            "classlevel" => {
                let progress = self.player.progress.get(&self.player.class);
                bounded(node, 0, f64::from(progress.map_or(1, |p| p.level)))
            }
            "metalevel" => bounded(node, 0, f64::from(self.mastery)),
            "powerrank" | "highestpowerlevel" => {
                bounded(node, 0, self.player.stats.power_rank() as f64)
            }
            "zonelevel" => self
                .zone
                .is_some_and(|zone| bounded(node, 0, f64::from(zone.level.get()))),
            "zonetag" => zone_tagged(node, self.zone),
            "profession" => int(node, 0).is_some_and(|of| {
                let level = self
                    .content
                    .professions
                    .level(of, self.player.crafting.skill(of));
                bounded(node, 1, level as f64)
            }),
            "stat" => int(node, 0).is_some_and(|stat| {
                let value = self.player.stats.value(stat as usize);
                bounded(node, 1, f64::from(value))
            }),
            "hascollection" => match node.param(0) {
                Some(Param::Collectables(listed)) => {
                    check(node, listed.iter().map(|listed| self.holds(listed)))
                }
                _ => unknown(node),
            },
            "hastitle" | "hastitleequipped" => match node.param(0) {
                Some(Param::Texts(titles)) => {
                    let held = if node.kind == "hastitle" {
                        &self.titles.owned
                    } else {
                        &self.titles.worn
                    };
                    check(node, titles.iter().map(|title| held.contains(title)))
                }
                _ => unknown(node),
            },
            "personalobjective" => match (node.param(0), flag(node, 2) || flag(node, 3)) {
                (Some(Param::Text(id)), false) => (self.completed)(id),
                (Some(Param::Text(_)), true) => (self.host)(node).unwrap_or_else(|| unknown(node)),
                _ => unknown(node),
            },
            "tags" => tagged(node, self.tagged),
            "permission" => int(node, 0).is_some_and(|bits| bits & !DEFAULT_PERMISSIONS == 0),
            "worldtype" => world_allows(std::slice::from_ref(node), self.world),
            "clubpermission" => int(node, 0)
                .and_then(|id| Permission::from_id(u8::try_from(id).ok()?))
                .is_some_and(|p| self.club.is_some_and(|standing| standing.has(p))),
            "clubmember" => self
                .club
                .is_some_and(|standing| standing.rank >= Rank::MEMBER),
            "fixtureactive" => match node.param(0) {
                Some(Param::Text(prefab)) => (self.fixture_active)(prefab),
                _ => unknown(node),
            },
            "patron" => !self.player.stats.holds(crate::stats::Source::Patron, &[]),
            _ => (self.host)(node).unwrap_or_else(|| unknown(node)),
        }
    }

    /// Whether it holds `collectable`: the host gives it, and it does not lack it;
    /// one the host says nothing of is not held, and the answer is unsure ([`Subject::decides`]).
    fn holds(&self, collectable: &Collectable) -> bool {
        let item = RecipeItem {
            collectable: collectable.clone(),
            kind: recipe_item_type::COLLECTABLE,
            ..RecipeItem::default()
        };
        let lacks = (self.lacks)(&item);
        if lacks.is_none() {
            UNSURE.with(|unsure| unsure.set(true));
        }
        lacks == Some(false)
    }
}

/// Whether `requirements`' `worldtype` nodes allow a world of the type `world`
/// ([`crate::converters`]' table). Each is checked by [`world_type_allows`] over its fields 0
/// and 1. The piñatas list Home, Storage and Hub in field 0 ("Pinatas can be used in Hub and
/// Club worlds"), and the bomb Discovery and Delve in field 1.
pub(crate) fn world_allows(requirements: &[Requirement], world: i64) -> bool {
    let mut nodes = requirements.iter().filter(|node| node.kind == "worldtype");
    nodes.all(|node| world_type_allows(ints(node, 0), ints(node, 1), world))
}

/// Whether a `worldtype` test lets in a world of the type `world`: those `only` lists, any when it
/// lists none, but those `never` lists (`FUN_14083d470`); an effect's condition tests it too
/// ([`libretrv_content::tables::Condition::WorldType`]).
pub(crate) fn world_type_allows(only: &[i64], never: &[i64], world: i64) -> bool {
    (only.is_empty() || only.contains(&world)) && !never.contains(&world)
}

/// Whether a `tags` node holds: every tag its field 0 lists, `tagged` saying of each.
fn tagged(node: &Requirement, tagged: &dyn Fn(&str) -> bool) -> bool {
    match node.param(0) {
        Some(Param::Texts(tags)) => !tags.is_empty() && tags.iter().all(|tag| tagged(tag)),
        _ => unknown(node),
    }
}

/// Whether a `zonetag` node holds in `zone`: it carries one of the tags its field 0 lists; never
/// outside a zone.
fn zone_tagged(node: &Requirement, zone: Option<&ZoneRecipe>) -> bool {
    match (node.param(0), zone) {
        (Some(Param::Texts(tags)), Some(zone)) => tags
            .iter()
            .any(|tag| zone.tags.iter().any(|own| own.eq_ignore_ascii_case(tag))),
        _ => false,
    }
}

/// Whether `node`'s field `at` is a whole number other than 0.
fn flag(node: &Requirement, at: u64) -> bool {
    int(node, at).is_some_and(|value| value != 0)
}

/// Field `at` of `node` as a list of whole numbers, empty when it is none.
fn ints(node: &Requirement, at: u64) -> &[i64] {
    match node.param(at) {
        Some(Param::Ints(values)) => values,
        _ => &[],
    }
}

/// Field `at` of `node` as a whole number.
fn int(node: &Requirement, at: u64) -> Option<i64> {
    match node.param(at)? {
        Param::Int(value) => Some(*value),
        _ => None,
    }
}

/// Whether `value` is within the bounds of `node`'s fields `at` and `at + 1` by the mode of field
/// `at + 2`.
fn bounded(node: &Requirement, at: u64, value: f64) -> bool {
    let bound = |at| match node.param(at)? {
        Param::Int(bound) => Some(*bound as f64),
        Param::Float(bound) => Some(f64::from(*bound)),
        _ => None,
    };
    match (int(node, at + 2), bound(at), bound(at + 1)) {
        (Some(0) | None, Some(low), _) => value >= low,
        (Some(1), _, Some(high)) => value <= high,
        (Some(2), Some(low), Some(high)) => (low..=high).contains(&value),
        _ => unknown(node),
    }
}

/// Whether what `node` lists is held, by its field 1, `held` saying of each.
fn check(node: &Requirement, mut held: impl Iterator<Item = bool>) -> bool {
    match int(node, 1) {
        Some(0) => held.any(|held| held),
        Some(1) => held.all(|held| held),
        Some(2) => !held.any(|held| held),
        _ => unknown(node),
    }
}

/// A node trvd does not test: it fails, the answer is unsure ([`Subject::decides`]), and its type
/// is logged the first time.
fn unknown(node: &Requirement) -> bool {
    static LOGGED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    UNSURE.with(|unsure| unsure.set(true));
    if LOGGED
        .lock()
        .is_ok_and(|mut logged| logged.insert(node.kind.clone()))
    {
        debug!(kind = %node.kind, "a requirement trvd does not test; it fails");
    }
    false
}

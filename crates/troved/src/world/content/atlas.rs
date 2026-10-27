//! The atlas troved serves: the hub's `AtlasPortalService` (component 0x7E6), built from troved's
//! tiers in place of the captured one (docs/worlds-plan.md step W9;
//! docs/research/w1-world-change-and-atlas.md section 5).
//!
//! The client draws the atlas from this service alone and evaluates each item's requirements
//! itself (FACT, w1 section 5): the atlas window (the install's `ui/atlas.swf`) shows a node per
//! item key, each node's items as its zone levels, and an item's enter button only when its
//! requirements pass. troved lists what it serves: the hub, and one type-1 item per zone level,
//! 0 Novice to 15 Uber 12, each with a `ZoneRankPowerRank` requirement of its level, so the
//! client locks every tier above the player's power rank, as troved's own check refuses it
//! ([`trove_world::Registry::tier_admission`], `crate::travel`). The official atlas's other
//! worlds (OBSERVED: 33 items of type 14, the tutorial and the geode hub) are left out: troved
//! does not serve them.
//!
//! | Part | troved's item | Basis |
//! |---|---|---|
//! | key, the node | `a0` to `a10` for levels 0 to 10, `a11` for 11 to 14, `rt1` for 15, `hub` | FACT the node names of `ui/atlas.swf`; OBSERVED which level each holds |
//! | id | [`tier_item_id`], [`HUB_ITEM_ID`] | ours; `SD_ATLAS_JOIN` field 0 carries it back (FACT, an Int32 there) |
//! | f0 type | 1 a tier, 4 the hub | FACT (w1 section 3) |
//! | f1 level, f21 | the tier | FACT f1, OBSERVED f21 equal to f1 |
//! | f14, f27, f28 | true, false, -1 for a tier; false, true, 0 for the hub | OBSERVED; f27 true shows the description in place of the requirement (FACT, `FUN_14016a5f0`) |
//! | f22, f23 | the install's name and description keys of each level's portal | FACT the keys; OBSERVED which level takes which |
//! | f29 | `ZoneRankPowerRank {level, false}` for a tier, none for the hub | FACT the class and its check, OBSERVED the form |
//! | every other field | as every official item holds it ([`common`]) | OBSERVED; meanings UNKNOWN |
//!
//! The official items of levels 13 to 15 also ask for a minimum of stat 39, Light (OBSERVED).
//! troved's players have no light yet, so its items ask for the power rank alone (ours).

use trove_entity::{Body, ObjectBuilder, POLYMORPHIC, Val};
use trove_world::worlds::ZoneLevel;

/// The atlas's component, `AtlasPortalService` (FACT, the client's registration index 1011).
pub const ATLAS_SERVICE: u64 = 0x7e6;

/// `portaldata` f0 of a tier's item: type 1, which the atlas joins with `SD_ATLAS_JOIN` (FACT,
/// w1 section 3.1).
pub const TIER_ITEM: i64 = 1;

/// `portaldata` f0 of the hub's item: type 4, which the atlas joins with `SD_JOIN_WORLD {0: 2}`
/// (FACT, w1 section 3.2).
pub const HUB_ITEM: i64 = 4;

/// The id of the hub's item (ours; its join does not carry it).
pub const HUB_ITEM_ID: i64 = 1;

/// The id of the item of tier 0; tier `n` has this plus `n` (ours: positive, where the official
/// atlas's are small negative numbers, OBSERVED).
const FIRST_TIER_ITEM_ID: i64 = 100;

/// The atlas window's node of the hub (FACT, a node name of `ui/atlas.swf`).
pub const HUB_NODE: &str = "hub";

/// The requirement class of a tier's item (FACT, the schema's `ZoneRankPowerRank`).
const POWER_RANK_REQUIREMENT: &str = "ZoneRankPowerRank";

/// The id of `tier`'s item: what `SD_ATLAS_JOIN` field 0 carries back when the atlas joins it.
#[must_use]
pub fn tier_item_id(tier: ZoneLevel) -> i64 {
    FIRST_TIER_ITEM_ID + i64::from(tier.get())
}

/// The tier whose item has the id `id`; `None` for any other id.
#[must_use]
pub fn item_tier(id: i64) -> Option<ZoneLevel> {
    let level = id.checked_sub(FIRST_TIER_ITEM_ID)?;
    ZoneLevel::new(u8::try_from(level).ok()?)
}

/// The atlas window's node of `tier`: `a0` to `a10` for levels 0 to 10, `a11`, the prime world,
/// for 11 to 14, and `rt1` for 15 (FACT: nodes of `ui/atlas.swf`; OBSERVED: the official atlas's
/// type-1 items of those levels are keyed so).
#[must_use]
pub fn node_key(tier: ZoneLevel) -> String {
    match tier.get() {
        level @ 0..=10 => format!("a{level}"),
        11..=14 => "a11".to_owned(),
        _ => "rt1".to_owned(),
    }
}

/// The name key of `tier`'s item, f22 (FACT: keys of the install's language table; OBSERVED:
/// the official items' of those levels).
#[must_use]
pub fn name_key(tier: ZoneLevel) -> String {
    match tier.get() {
        level @ 0..=10 => format!("$prefabs_placeable_portal_adventure_rank{level}_name"),
        11..=14 => "$atlas_prime_world".to_owned(),
        _ => "$atlas_maxuber_world".to_owned(),
    }
}

/// The description key of `tier`'s item, f23 (FACT and OBSERVED, as [`name_key`]).
#[must_use]
pub fn description_key(tier: ZoneLevel) -> String {
    match tier.get() {
        level @ 0..=14 => format!("$prefabs_placeable_portal_adventure_rank{level}_description"),
        _ => "$atlas_maxuber_world_desc".to_owned(),
    }
}

/// The hub item's name and description keys (FACT and OBSERVED, as [`name_key`]).
pub const HUB_NAME_KEY: &str = "$prefabs_placeable_portal_hub_trove_item_name";
/// See [`HUB_NAME_KEY`].
pub const HUB_DESCRIPTION_KEY: &str = "$prefabs_placeable_portal_hub_trove_item_description";

/// The atlas's component body: the hub's item, then one item per zone level, Novice first.
///
/// # Panics
///
/// Never: every class and field is the schema's (the tests build it).
#[must_use]
pub fn atlas_body() -> Vec<u8> {
    let mut items = vec![item(HUB_NODE, HUB_ITEM_ID, hub_portal())];
    items.extend(
        ZoneLevel::all().map(|tier| item(&node_key(tier), tier_item_id(tier), tier_portal(tier))),
    );
    let mut mapping = ObjectBuilder::new("portalmapping").expect("in the schema");
    mapping
        .set(0, Val::List(items))
        .expect("an objectarray of items");
    let mut body = Body::new(ATLAS_SERVICE).expect("in the schema");
    body.set(0, mapping.into_val()).expect("the portal mapping");
    body.encode()
}

/// A `portalmapitem`: its key, its portal data and its id.
fn item(key: &str, id: i64, portal: ObjectBuilder) -> Val {
    let mut item = ObjectBuilder::new("portalmapitem").expect("in the schema");
    item.set(0, Val::Str(key.to_owned()))
        .and_then(|item| item.set(1, portal.into_val()))
        .and_then(|item| item.set(2, Val::I64(id)))
        .expect("the item's fields");
    item.into_val()
}

/// The `portaldata` of `tier`'s item (module docs).
fn tier_portal(tier: ZoneLevel) -> ObjectBuilder {
    let level = i64::from(tier.get());
    let mut portal = common();
    portal
        .set(0, Val::Int(TIER_ITEM))
        .and_then(|p| p.set(1, Val::Int(level)))
        .and_then(|p| p.set(14, Val::Bool(true)))
        .and_then(|p| p.set(21, Val::Int(level)))
        .and_then(|p| p.set(22, Val::Str(name_key(tier))))
        .and_then(|p| p.set(23, Val::Str(description_key(tier))))
        .and_then(|p| p.set(27, Val::Bool(false)))
        .and_then(|p| p.set(28, Val::Int(-1)))
        .and_then(|p| p.set(29, Val::List(vec![power_rank_requirement(tier)])))
        .expect("the tier item's fields");
    portal
}

/// The `portaldata` of the hub's item (module docs).
fn hub_portal() -> ObjectBuilder {
    let mut portal = common();
    portal
        .set(0, Val::Int(HUB_ITEM))
        .and_then(|p| p.set(1, Val::Int(0)))
        .and_then(|p| p.set(14, Val::Bool(false)))
        .and_then(|p| p.set(21, Val::Int(0)))
        .and_then(|p| p.set(22, Val::Str(HUB_NAME_KEY.to_owned())))
        .and_then(|p| p.set(23, Val::Str(HUB_DESCRIPTION_KEY.to_owned())))
        .and_then(|p| p.set(27, Val::Bool(true)))
        .and_then(|p| p.set(28, Val::Int(0)))
        .and_then(|p| p.set(29, Val::List(Vec::new())))
        .expect("the hub item's fields");
    portal
}

/// A `portaldata` with the fields every official type-1 and type-4 item holds alike (OBSERVED, the
/// hub's atlas; meanings UNKNOWN): the floats f2 and f6 -1, no portal keys (f3), empty strings
/// f4, f11, f25 and f26, the int64s f5 and f10 0, the bools f7, f8, f19 and f24 false (f8 true
/// would take the level from the player's world, FACT `FUN_14016a5f0`), the ints f9, f15, f16 and
/// f17 -1, and the intpair f13 (-1, -1).
fn common() -> ObjectBuilder {
    let mut portal = ObjectBuilder::new("portaldata").expect("in the schema");
    for num in [2, 6] {
        portal.set(num, Val::F32(-1.0)).expect("a float");
    }
    portal
        .set(3, Val::List(Vec::new()))
        .expect("an array of strings");
    for num in [4, 11, 25, 26] {
        portal.set(num, Val::Str(String::new())).expect("a string");
    }
    for num in [5, 10] {
        portal.set(num, Val::I64(0)).expect("an int64");
    }
    for num in [7, 8, 19, 24] {
        portal.set(num, Val::Bool(false)).expect("a bool");
    }
    for num in [9, 15, 16, 17] {
        portal.set(num, Val::Int(-1)).expect("an int");
    }
    portal.set(13, Val::Ints(vec![-1, -1])).expect("an intpair");
    portal
}

/// `ZoneRankPowerRank {level: tier, by world: false}` as a `polymorphicobject`, the base's string
/// empty (OBSERVED, the official form of every tier's requirement).
fn power_rank_requirement(tier: ZoneLevel) -> Val {
    let mut requirement = ObjectBuilder::new(POWER_RANK_REQUIREMENT).expect("in the schema");
    requirement
        .set_in(0, 0, Val::Str(String::new()))
        .and_then(|r| r.set_in(1, 0, Val::Int(i64::from(tier.get()))))
        .and_then(|r| r.set_in(1, 1, Val::Bool(false)))
        .expect("the requirement's fields");
    let mut holder = ObjectBuilder::new(POLYMORPHIC).expect("in the schema");
    holder
        .set(0, Val::Str(POWER_RANK_REQUIREMENT.to_owned()))
        .and_then(|h| h.set(1, requirement.into_val()))
        .expect("the polymorphic object");
    holder.into_val()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use trove_content::Install;
    use trove_content::tables::LanguageTable;
    use trove_entity::{ComponentView, Obj};

    use super::*;

    /// The items of an atlas body, each its key, id and portal data.
    fn items(body: &[u8]) -> Vec<(String, i64, Obj)> {
        let view = ComponentView::parse(ATLAS_SERVICE, body).unwrap();
        assert_eq!(view.notes(), []);
        let Some(Val::Obj(mapping)) = view.get(0, 0) else {
            panic!("no portal mapping")
        };
        let Some(Val::List(items)) = mapping.get(0, 0) else {
            panic!("no items")
        };
        items
            .iter()
            .map(|item| {
                let Val::Obj(item) = item else {
                    panic!("an item that is no object")
                };
                let Some(Val::Str(key)) = item.get(0, 0) else {
                    panic!("an item without a key")
                };
                let Some(Val::I64(id)) = item.get(0, 2) else {
                    panic!("an item without an id")
                };
                let Some(Val::Obj(portal)) = item.get(0, 1) else {
                    panic!("an item without portal data")
                };
                (key.clone(), *id, portal.clone())
            })
            .collect()
    }

    fn int(portal: &Obj, num: u64) -> Option<i64> {
        match portal.get(0, num) {
            Some(Val::Int(value)) => Some(*value),
            _ => None,
        }
    }

    fn text(portal: &Obj, num: u64) -> Option<&str> {
        match portal.get(0, num) {
            Some(Val::Str(value)) => Some(value),
            _ => None,
        }
    }

    #[test]
    fn the_atlas_lists_the_hub_and_a_locked_item_per_tier() {
        let items = items(&atlas_body());
        assert_eq!(items.len(), 17);
        let (key, id, hub) = &items[0];
        assert_eq!((key.as_str(), *id), (HUB_NODE, HUB_ITEM_ID));
        assert_eq!((int(hub, 0), int(hub, 28)), (Some(HUB_ITEM), Some(0)));
        assert_eq!(hub.get(0, 27), Some(&Val::Bool(true)));
        assert_eq!(hub.get(0, 29), Some(&Val::List(Vec::new())));
        for ((key, id, portal), tier) in items[1..].iter().zip(ZoneLevel::all()) {
            let level = i64::from(tier.get());
            assert_eq!(*key, node_key(tier));
            assert_eq!(item_tier(*id), Some(tier));
            assert_eq!(int(portal, 0), Some(TIER_ITEM), "{tier}");
            assert_eq!(
                (int(portal, 1), int(portal, 21)),
                (Some(level), Some(level))
            );
            assert_eq!(int(portal, 28), Some(-1));
            assert_eq!(portal.get(0, 14), Some(&Val::Bool(true)));
            assert_eq!(portal.get(0, 27), Some(&Val::Bool(false)));
            assert_eq!(text(portal, 22), Some(name_key(tier).as_str()));
            assert_eq!(text(portal, 23), Some(description_key(tier).as_str()));
            // One requirement: the tier's power rank, by the item's level, not the world's.
            let Some(Val::List(requirements)) = portal.get(0, 29) else {
                panic!("{tier}: no requirements")
            };
            assert_eq!(requirements.len(), 1, "{tier}");
            let Val::Obj(holder) = &requirements[0] else {
                panic!("{tier}: a requirement that is no object")
            };
            assert_eq!(text(holder, 0), Some(POWER_RANK_REQUIREMENT));
            let Some(Val::Obj(requirement)) = holder.get(0, 1) else {
                panic!("{tier}: no requirement object")
            };
            assert_eq!(requirement.get(1, 0), Some(&Val::Int(level)));
            assert_eq!(requirement.get(1, 1), Some(&Val::Bool(false)));
            // The fields every official item holds alike.
            assert_eq!(portal.get(0, 13), Some(&Val::Ints(vec![-1, -1])));
            assert_eq!(portal.get(0, 2), Some(&Val::F32(-1.0)));
            assert_eq!(int(portal, 9), Some(-1));
        }
        // Every id is another, every node one of the window's.
        let ids: BTreeSet<i64> = items.iter().map(|(_, id, _)| *id).collect();
        assert_eq!(ids.len(), items.len());
        let nodes: BTreeSet<&str> = items.iter().map(|(key, _, _)| key.as_str()).collect();
        let window: BTreeSet<String> = (0..=11)
            .map(|n| format!("a{n}"))
            .chain(["rt1".to_owned(), "hub".to_owned()])
            .collect();
        assert_eq!(
            nodes,
            window.iter().map(String::as_str).collect::<BTreeSet<_>>()
        );
    }

    #[test]
    fn an_item_id_names_its_tier_alone() {
        for tier in ZoneLevel::all() {
            assert_eq!(item_tier(tier_item_id(tier)), Some(tier));
        }
        assert_eq!(item_tier(HUB_ITEM_ID), None);
        assert_eq!(item_tier(FIRST_TIER_ITEM_ID - 1), None);
        assert_eq!(item_tier(FIRST_TIER_ITEM_ID + 16), None);
        assert_eq!(item_tier(-3), None);
        assert_eq!(item_tier(i64::MIN), None);
        // The ids fit the join's Int32 field 0.
        assert!(i32::try_from(tier_item_id(ZoneLevel::MAX)).is_ok());
        assert_eq!(node_key(ZoneLevel::NOVICE), "a0");
        assert_eq!(node_key(ZoneLevel::new(10).unwrap()), "a10");
        assert_eq!(node_key(ZoneLevel::new(13).unwrap()), "a11");
        assert_eq!(node_key(ZoneLevel::MAX), "rt1");
    }

    /// The install `TROVE_INSTALL` names (a 103-457 one), if it is set and there.
    fn install() -> Option<Install> {
        let Some(root) = std::env::var_os("TROVE_INSTALL") else {
            eprintln!("TROVE_INSTALL is not set: skipped");
            return None;
        };
        let root = std::path::PathBuf::from(root);
        if !root.join("manifest.txt").is_file() {
            eprintln!("no Trove install at {}: skipped", root.display());
            return None;
        }
        Some(Install::open(root).expect("the install opens"))
    }

    #[test]
    fn the_install_holds_every_key_and_node_of_the_atlas() {
        let Some(install) = install() else { return };
        let english = LanguageTable::load(&install, "en").unwrap();
        let keys = ZoneLevel::all()
            .flat_map(|tier| [name_key(tier), description_key(tier)])
            .chain([HUB_NAME_KEY.to_owned(), HUB_DESCRIPTION_KEY.to_owned()]);
        for key in keys {
            assert!(english.get(&key).is_some(), "{key}");
        }
        // The window's movie names every node an item is keyed by.
        let movie = install.read("ui/atlas.swf").unwrap();
        assert_eq!(&movie[..3], b"CWS", "a zlib-compressed movie");
        let mut names = Vec::new();
        flate2::read::ZlibDecoder::new(&movie[8..])
            .read_to_end(&mut names)
            .unwrap();
        let nodes = ZoneLevel::all().map(node_key).chain([HUB_NODE.to_owned()]);
        // A name stands alone: no letter, digit or underscore on either side.
        let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
        for node in nodes {
            let len = node.len();
            let alone = names
                .windows(len + 2)
                .any(|at| &at[1..=len] == node.as_bytes() && !word(at[0]) && !word(at[len + 1]));
            assert!(alone, "{node}");
        }
    }

    use std::io::Read as _;
}

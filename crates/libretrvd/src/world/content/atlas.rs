//! The atlas trvd serves: the hub's `AtlasPortalService` (component 0x7E6), built from trvd's
//! tiers in place of the captured one (docs/research/w1-world-change-and-atlas.md section 5).
//!
//! The client draws the atlas from this service alone and checks each item's requirements itself
//! (FACT, w1 section 5): the window (`ui/atlas.swf`) shows a node per item key, its items as zone
//! levels, and an enter button only when the requirements pass. trvd lists the hub and one
//! type-1 item per zone level, 0 Novice to 15 Uber 12, each requiring its level's power rank and,
//! from level 13, its Light ([`ZoneLevel::light_gate`]), so the client locks what trvd's own
//! check refuses ([`libretrv_world::Registry::tier_admission`], `crate::travel`). The Shadow Tower
//! lobby is the official `stlobby` item with trvd's id ([`LOBBY_ITEM_ID`]; FACT, the client's
//! lobby join `FUN_14038fda0` looks that key up), locked below [`LOBBY_LEVEL`]'s power rank and
//! listed even when trvd has no tower (its join is then refused).
//!
//! Every node of the window must have items, so the worlds trvd does not serve are listed too
//! ([`OTHER_WORLDS`], the tutorial and the geode hub): the movie makes every node selectable, and
//! entering one without items crashes the client, which looks the shown level up without checking
//! it found an item (FACT, w1 section 7, `FUN_140169bc0`). Those items are the official atlas's,
//! ids included (OBSERVED, the same 52 in every golden), with trvd's requirements; their joins
//! are refused with `NM_WORLD_INFO {0: 5}`, `$WorldNotFound` (`crate::travel`), but the Sky
//! Realm's ([`SKY_ITEM_ID`]), which trvd serves, the geode hub's, which it serves with
//! `world.geode_hub`, and the adventure2 worlds' whose file names the node (data/adventure2
//! `atlas_node`), which it serves with each world's switch (`world.everdark`, `world.drowned`,
//! `world.skylands`; [`adventure2_item`]; listed either way, for the window's sake).
//!
//! | Part | trvd's item | Basis |
//! |---|---|---|
//! | key, the node | `a0` to `a10` for levels 0 to 10, `a11` for 11 to 14, `rt1` for 15, `hub` | FACT the node names of `ui/atlas.swf`; OBSERVED which level each holds |
//! | id | [`tier_item_id`], [`HUB_ITEM_ID`]; the official ids for the worlds trvd does not serve | ours; `SD_ATLAS_JOIN` field 0 carries it back (FACT, an Int32 there); OBSERVED |
//! | f0 type | 1 a tier, 4 the hub, 14 another world | FACT (w1 section 3) |
//! | f1 level, f21 | the tier | FACT f1, OBSERVED f21 equal to f1 |
//! | f3 | none for a tier, the world's portal key for another | OBSERVED |
//! | f14, f27, f28 | true, false, -1 for a tier; false, true, 0 for the hub | OBSERVED; f27 true shows the description in place of the requirement (FACT, `FUN_14016a5f0`) |
//! | f22, f23 | the install's name and description keys of each level's portal | FACT the keys; OBSERVED which level takes which |
//! | f29 | `ZoneRankPowerRank {level, false}` for a tier, then from level 13 `Stat {39, the level's Light, 0, 0 Min}`; none for the hub | FACT the classes and their checks, OBSERVED the forms and order |
//! | every other field | as every official item holds it ([`common`]) | OBSERVED; meanings UNKNOWN |
//!
//! The Light requirements are the official atlas's 16 (OBSERVED, 11 copies): the items of levels
//! 13 to 15 of the tiers, the Drowned worlds, the Cursed Skylands, the Igneous Islands and the
//! Geode, and the Geode's of level 12 (100). The Shadow Tower's lobby asks for none.

use std::ops::RangeInclusive;

use libretrv_entity::{Body, ObjectBuilder, POLYMORPHIC, Val};
use libretrv_world::worlds::{WorldKey, ZoneLevel};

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

/// The id of the Shadow Tower lobby's item (ours).
pub const LOBBY_ITEM_ID: i64 = 2;

/// The atlas window's node of the lobby's item (OBSERVED, the official `stlobby`, as the lobby's
/// other fields).
const LOBBY_NODE: &str = "stlobby";

/// `portaldata` f0 of the lobby's item and the other worlds': type 14, which the atlas joins with
/// `SD_ATLAS_JOIN` field 17 set and its key in field 5 (FACT, w1 section 3.1).
const WORLD_ITEM: i64 = 14;

/// `portaldata` f0 of the tutorial's item: type 23, which the atlas joins with
/// `SD_JOIN_WORLD {0: 5}` (FACT, w1 section 3.2).
const TUTORIAL_ITEM: i64 = 23;

/// The lobby item's zone level, Uber 1, whose power rank its requirement asks for.
pub const LOBBY_LEVEL: ZoneLevel = ZoneLevel::new(4).expect("a zone level");

/// The lobby item's portal key, f3.
const LOBBY_KEY: &str = "shadowtower_lobby";

/// The lobby item's name and description keys.
const LOBBY_NAME_KEY: &str = "$prefabs_placeable_portal_shadowtower_lobby_name";
/// See [`LOBBY_NAME_KEY`].
const LOBBY_DESCRIPTION_KEY: &str = "$prefabs_placeable_portal_shadowtower_lobby_description";

/// The id of the item of tier 0; tier `n` has this plus `n` (ours: positive, where the official
/// atlas's are small negative numbers, OBSERVED).
const FIRST_TIER_ITEM_ID: i64 = 100;

/// The atlas window's node of the hub (FACT, a node name of `ui/atlas.swf`).
pub const HUB_NODE: &str = "hub";

/// The requirement class of a tier's item (FACT, the schema's `ZoneRankPowerRank`).
const POWER_RANK_REQUIREMENT: &str = "ZoneRankPowerRank";

/// The requirement class of a high level's Light (FACT, the schema's `Stat`).
const STAT_REQUIREMENT: &str = "Stat";

/// The `Stat` requirement's stat: 39, Light (FACT, the stat enum; OBSERVED on all 16).
const LIGHT_STAT: i64 = 39;

/// The `Stat` requirement's comparison: 0, `Min` (FACT, the enum at `0x141362240`; OBSERVED).
const AT_LEAST: i64 = 0;

/// The tutorial's item's id (OBSERVED, the official atlas).
const TUTORIAL_ITEM_ID: i64 = -2;

/// The Sky Realm's item's id, its `sky` node's one item of level 4 (OBSERVED, the official atlas
/// and the Radiant Ruins capture's `SD_ATLAS_JOIN` f0), which trvd serves (`crate::travel`).
pub const SKY_ITEM_ID: i64 = -46;

/// The geode hub's item's id (OBSERVED, the official atlas).
const GEODE_HUB_ITEM_ID: i64 = -47;

/// The ids of every item of the atlas [`atlas_body`] sends, in its order: what an `SD_ATLAS_JOIN`
/// can name.
pub fn atlas_item_ids() -> impl Iterator<Item = i64> {
    let tiers = ZoneLevel::all().map(tier_item_id);
    let others = OTHER_WORLDS.iter().flat_map(OtherWorld::ids);
    std::iter::once(HUB_ITEM_ID)
        .chain(tiers)
        .chain([LOBBY_ITEM_ID, TUTORIAL_ITEM_ID])
        .chain(others)
        .chain([GEODE_HUB_ITEM_ID])
}

/// The adventure2 world and level whose item has the id `id`: the `OTHER_WORLDS` row that holds
/// the id (OBSERVED, ids -19 - (L - 6) for the Drowned World, -43/-44 the Everdark's), its level,
/// and the built-in file whose `atlas_node` is the row's node and which serves that level, which
/// trvd serves with that world's switch (`crate::travel`); `None` for any other id.
#[must_use]
pub fn adventure2_item(id: i64) -> Option<(WorldKey, ZoneLevel)> {
    let world = OTHER_WORLDS
        .iter()
        .find(|world| world.ids().any(|own| own == id))?;
    let level = world.levels.clone().find(|&level| world.id(level) == id)?;
    let level = ZoneLevel::new(level)?;
    let key = WorldKey::all().find(|key| {
        let file = key.file();
        file.atlas_node.as_deref() == Some(world.node) && file.serves(level)
    })?;
    Some((key, level))
}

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

/// The atlas's component body: the hub's item, then one item per zone level, Novice first, then
/// the Shadow Tower's lobby, then the official worlds trvd does not serve (module docs).
///
/// # Panics
///
/// Never: every class and field is the schema's (the tests build it).
#[must_use]
pub fn atlas_body() -> Vec<u8> {
    let hub_portal = hub_form(HUB_ITEM, HUB_NAME_KEY, HUB_DESCRIPTION_KEY, 0);
    let mut items = vec![item(HUB_NODE, HUB_ITEM_ID, hub_portal)];
    items.extend(
        ZoneLevel::all().map(|tier| item(&node_key(tier), tier_item_id(tier), tier_portal(tier))),
    );
    items.push(item(LOBBY_NODE, LOBBY_ITEM_ID, lobby_portal()));
    items.push(tutorial());
    items.extend(OTHER_WORLDS.iter().flat_map(OtherWorld::items));
    items.push(geode_hub());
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
        .and_then(|p| p.set(29, requirements(tier, tier.light_gate())))
        .expect("the tier item's fields");
    portal
}

/// The `portaldata` of the lobby's item (module docs): the official `stlobby`, a world's item
/// with f27 true.
fn lobby_portal() -> ObjectBuilder {
    let mut portal = world_portal(
        LOBBY_LEVEL,
        LOBBY_KEY,
        (LOBBY_NAME_KEY, LOBBY_DESCRIPTION_KEY.to_owned()),
        None,
    );
    portal.set(27, Val::Bool(true)).expect("a bool");
    portal
}

/// The `portaldata` of a type-14 world's item of `tier` (OBSERVED, every such item of the official
/// atlas): a tier's of that level but for its type, its portal key `portal` (f3), its name and
/// description keys and the Light it asks for, `light`.
fn world_portal(
    tier: ZoneLevel,
    portal: &str,
    (name, description): (&str, String),
    light: Option<i64>,
) -> ObjectBuilder {
    let mut data = tier_portal(tier);
    data.set(0, Val::Int(WORLD_ITEM))
        .and_then(|p| p.set(3, Val::List(vec![Val::Str(portal.to_owned())])))
        .and_then(|p| p.set(22, Val::Str(name.to_owned())))
        .and_then(|p| p.set(23, Val::Str(description)))
        .and_then(|p| p.set(29, requirements(tier, light)))
        .expect("the world item's fields");
    data
}

/// A world of the official atlas trvd does not serve: its node and the type-14 items the
/// official atlas lists for it, one per zone level (OBSERVED).
struct OtherWorld {
    /// The node, the items' key.
    node: &'static str,
    /// The official id of the item of its first level; each next level's is one less.
    first_id: i64,
    /// Its zone levels.
    levels: RangeInclusive<u8>,
    /// Its portal key, f3.
    portal: &'static str,
    /// Its name key, f22.
    name: &'static str,
    /// Its description key, f23, `{}` standing for the level.
    description: &'static str,
    /// The lowest of its levels whose item asks for the level's Light
    /// ([`ZoneLevel::light_minimum`]; OBSERVED: 13 for the adventure worlds, 12 for the Geode).
    light_from: u8,
}

/// The official atlas's type-14 worlds but the lobby, all of which trvd does not serve
/// (OBSERVED, the official atlas; module docs).
const OTHER_WORLDS: [OtherWorld; 6] = [
    OtherWorld {
        node: "f6",
        first_id: -19,
        levels: 6..=15,
        portal: "adventure2portal_flood",
        name: "$atlas_drowned_worled",
        description: "$prefabs_placeable_portal_adventure2_flood_rank{}_item_description",
        light_from: 13,
    },
    OtherWorld {
        node: "h8",
        first_id: -29,
        levels: 8..=15,
        portal: "adventure2portal_highlands",
        name: "$atlas_cursed_skylands",
        description: "$prefabs_placeable_portal_adventure2_highlands_rank{}_item_description",
        light_from: 13,
    },
    OtherWorld {
        node: "l10",
        first_id: -37,
        levels: 10..=15,
        portal: "adventure2portal_flood_lava",
        name: "$atlas_igneous_islands",
        description: "$prefabs_placeable_portal_adventure2_floodlava_rank{}_item_description",
        light_from: 13,
    },
    OtherWorld {
        node: "e11",
        first_id: -43,
        levels: 11..=12,
        portal: "adventure2portal_shadow",
        name: "$atlas_everdark_shores",
        description: "$prefabs_placeable_portal_adventure2_shadow_rank{}_item_description",
        light_from: 13,
    },
    OtherWorld {
        node: "sky",
        first_id: SKY_ITEM_ID,
        levels: 4..=4,
        portal: "skyrealm",
        name: "$prefabs_placeable_portal_sky_interactive_sign_title",
        description: "$prefabs_placeable_portal_sky_interactive_sign_content",
        light_from: 13,
    },
    OtherWorld {
        node: "geode11",
        first_id: -48,
        levels: 11..=15,
        portal: "geode_vug",
        name: "$atlas_geode_topside",
        description: "$prefabs_placeable_portal_geode_adventure_rank{}_description",
        light_from: 12,
    },
];

impl OtherWorld {
    /// The id of its item of `level`.
    fn id(&self, level: u8) -> i64 {
        self.first_id - i64::from(level - self.levels.start())
    }

    /// Its items' ids, the first level's first.
    fn ids(&self) -> impl Iterator<Item = i64> + '_ {
        self.levels.clone().map(|level| self.id(level))
    }

    /// Its items, the first level's first.
    fn items(&self) -> impl Iterator<Item = Val> + '_ {
        self.levels.clone().map(|level| {
            let tier = ZoneLevel::new(level).expect("a zone level");
            let id = self.id(level);
            let description = self.description.replace("{}", &level.to_string());
            let light = (level >= self.light_from).then(|| tier.light_minimum());
            let portal = world_portal(tier, self.portal, (self.name, description), light);
            item(self.node, id, portal)
        })
    }
}

/// The official atlas's tutorial: its item, type 23, which the atlas joins with
/// `SD_JOIN_WORLD {0: 5}` (FACT, w1 section 3.2), every field as the official atlas holds it
/// (OBSERVED).
fn tutorial() -> Val {
    let mut portal = hub_form(TUTORIAL_ITEM, "$Tutorial", "$Tutorial_description", -1);
    portal
        .set(
            3,
            Val::List(vec![Val::Str("adventureportal_tutorial".to_owned())]),
        )
        .and_then(|p| p.set(17, Val::Int(0)))
        .expect("the tutorial's fields");
    item("tutorial01", TUTORIAL_ITEM_ID, portal)
}

/// The official atlas's geode hub: its item, type 4 as the hub's, f28 1, so the atlas joins it
/// with `SD_JOIN_WORLD {0: 2, 5: 1}` (FACT, w1 section 3.2), every field as the official atlas
/// holds it (OBSERVED).
fn geode_hub() -> Val {
    let portal = hub_form(
        HUB_ITEM,
        "$prefabs_placeable_portal_hub_geode_item_name",
        "$prefabs_placeable_portal_hub_geode_item_description",
        1,
    );
    item("geode", GEODE_HUB_ITEM_ID, portal)
}

/// The `portaldata` of an item of level 0 of type `kind` with neither requirements nor portal
/// keys, the description shown in place of a requirement and `f28` its f28: the hub's form
/// (OBSERVED: the hub's, the geode hub's and the tutorial's).
fn hub_form(kind: i64, name: &str, description: &str, f28: i64) -> ObjectBuilder {
    let mut portal = common();
    portal
        .set(0, Val::Int(kind))
        .and_then(|p| p.set(1, Val::Int(0)))
        .and_then(|p| p.set(14, Val::Bool(false)))
        .and_then(|p| p.set(21, Val::Int(0)))
        .and_then(|p| p.set(22, Val::Str(name.to_owned())))
        .and_then(|p| p.set(23, Val::Str(description.to_owned())))
        .and_then(|p| p.set(27, Val::Bool(true)))
        .and_then(|p| p.set(28, Val::Int(f28)))
        .and_then(|p| p.set(29, Val::List(Vec::new())))
        .expect("the hub-like item's fields");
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

/// An item's requirements, f29, at `tier`: its power rank, then, where `light` is given, the
/// Light it asks for (OBSERVED, the official atlas's order).
fn requirements(tier: ZoneLevel, light: Option<i64>) -> Val {
    let light = light.map(light_requirement);
    Val::List(
        std::iter::once(power_rank_requirement(tier))
            .chain(light)
            .collect(),
    )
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
    polymorphic(POWER_RANK_REQUIREMENT, requirement)
}

/// `Stat {39, minimum, 0, Min}`, Light of `minimum` or more, as a `polymorphicobject`, the base's
/// string empty (OBSERVED, the official form of all 16 Light requirements; FACT, the check
/// `FUN_1408596a0` compares the player's computed stat).
fn light_requirement(minimum: i64) -> Val {
    // At most 10,000, which an f32 holds exactly.
    let minimum = minimum as f32;
    let mut requirement = ObjectBuilder::new(STAT_REQUIREMENT).expect("in the schema");
    requirement
        .set_in(0, 0, Val::Str(String::new()))
        .and_then(|r| r.set_in(1, 0, Val::Int(LIGHT_STAT)))
        .and_then(|r| r.set_in(1, 1, Val::F32(minimum)))
        .and_then(|r| r.set_in(1, 2, Val::F32(0.0)))
        .and_then(|r| r.set_in(1, 3, Val::Int(AT_LEAST)))
        .expect("the requirement's fields");
    polymorphic(STAT_REQUIREMENT, requirement)
}

/// `requirement`, of the schema class `class`, as a `polymorphicobject`.
fn polymorphic(class: &str, requirement: ObjectBuilder) -> Val {
    let mut holder = ObjectBuilder::new(POLYMORPHIC).expect("in the schema");
    holder
        .set(0, Val::Str(class.to_owned()))
        .and_then(|h| h.set(1, requirement.into_val()))
        .expect("the polymorphic object");
    holder.into_val()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use libretrv_content::Install;
    use libretrv_content::tables::LanguageTable;
    use libretrv_entity::{ComponentView, Obj};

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

    /// An item's requirements, each its class and its own section.
    fn requirements(portal: &Obj) -> Vec<(String, Obj)> {
        let Some(Val::List(requirements)) = portal.get(0, 29) else {
            panic!("no requirements")
        };
        requirements
            .iter()
            .map(|holder| {
                let Val::Obj(holder) = holder else {
                    panic!("a requirement that is no object")
                };
                let Some(Val::Obj(requirement)) = holder.get(0, 1) else {
                    panic!("no requirement object")
                };
                let class = text(holder, 0).expect("a class").to_owned();
                (class, requirement.clone())
            })
            .collect()
    }

    /// The Light an item asks for: its `Stat` requirement's bound, which must follow its power
    /// rank's, in the official form (module docs); `None` for an item without requirements.
    fn light_asked(portal: &Obj) -> Option<f32> {
        let requirements = requirements(portal);
        let (class, power) = requirements.first()?;
        assert_eq!(class, POWER_RANK_REQUIREMENT);
        assert_eq!(power.get(1, 1), Some(&Val::Bool(false)));
        let (class, light) = requirements.get(1)?;
        assert_eq!((class.as_str(), requirements.len()), (STAT_REQUIREMENT, 2));
        assert_eq!(light.get(1, 0), Some(&Val::Int(LIGHT_STAT)));
        assert_eq!(light.get(1, 2), Some(&Val::F32(0.0)));
        assert_eq!(light.get(1, 3), Some(&Val::Int(AT_LEAST)));
        match light.get(1, 1) {
            Some(Val::F32(minimum)) => Some(*minimum),
            other => panic!("a bound that is no float: {other:?}"),
        }
    }

    /// The atlas window's nodes: the keys of the paths of `ui/atlas.swf` (FACT, its class `Atlas`,
    /// `path0` to `path8`), each of them selectable (module docs).
    const WINDOW_NODES: [&str; 23] = [
        "tutorial01",
        "hub",
        "a0",
        "a1",
        "a2",
        "a3",
        "a4",
        "a5",
        "a6",
        "a7",
        "a8",
        "a9",
        "a10",
        "a11",
        "f6",
        "h8",
        "l10",
        "stlobby",
        "e11",
        "sky",
        "geode",
        "geode11",
        "rt1",
    ];

    #[test]
    fn the_atlas_lists_the_hub_and_a_locked_item_per_tier() {
        let items = items(&atlas_body());
        // The official atlas's 52 (OBSERVED).
        assert_eq!(items.len(), 52);
        let ids: Vec<i64> = items.iter().map(|(_, id, _)| *id).collect();
        assert_eq!(atlas_item_ids().collect::<Vec<_>>(), ids);
        let (key, id, hub) = &items[0];
        assert_eq!((key.as_str(), *id), (HUB_NODE, HUB_ITEM_ID));
        assert_eq!((int(hub, 0), int(hub, 28)), (Some(HUB_ITEM), Some(0)));
        assert_eq!(hub.get(0, 27), Some(&Val::Bool(true)));
        assert_eq!(hub.get(0, 29), Some(&Val::List(Vec::new())));
        let (key, id, lobby) = &items[17];
        assert_eq!(
            (key.as_str(), *id, int(lobby, 0)),
            (LOBBY_NODE, LOBBY_ITEM_ID, Some(WORLD_ITEM))
        );
        assert_eq!(
            lobby.get(0, 3),
            Some(&Val::List(vec![Val::Str(LOBBY_KEY.to_owned())]))
        );
        assert_eq!(lobby.get(0, 27), Some(&Val::Bool(true)));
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
            // The tier's power rank, by the item's level, not the world's, then from level 13
            // its Light.
            let (_, power) = &requirements(portal)[0];
            assert_eq!(power.get(1, 0), Some(&Val::Int(level)));
            let light = tier.light_gate().map(|light| light as f32);
            assert_eq!(light_asked(portal), light, "{tier}");
            // The fields every official item holds alike.
            assert_eq!(portal.get(0, 13), Some(&Val::Ints(vec![-1, -1])));
            assert_eq!(portal.get(0, 2), Some(&Val::F32(-1.0)));
            assert_eq!(int(portal, 9), Some(-1));
        }
        // Every id is another. Every node of the window has an item, and every item is keyed by
        // a node of the window: a node without one crashes the client on enter (module docs).
        let ids: BTreeSet<i64> = items.iter().map(|(_, id, _)| *id).collect();
        assert_eq!(ids.len(), items.len());
        let nodes: BTreeSet<&str> = items.iter().map(|(key, _, _)| key.as_str()).collect();
        assert_eq!(nodes, BTreeSet::from(WINDOW_NODES));
        // A world trvd does not serve: the official item, the requirement trvd's.
        let (key, id, flood) = &items[18 + 3];
        assert_eq!((key.as_str(), *id), ("f6", -21));
        assert_eq!((int(flood, 0), int(flood, 1)), (Some(WORLD_ITEM), Some(8)));
        assert_eq!(
            text(flood, 23),
            Some("$prefabs_placeable_portal_adventure2_flood_rank8_item_description")
        );
        assert_eq!(light_asked(flood), None, "the power rank alone below 13");
        assert_eq!(light_asked(lobby), None, "the lobby asks for no Light");
        // The official atlas's 16 Light requirements: levels 13 to 15 of the tiers and of four
        // other worlds, and the Geode's 100 at 12.
        let mut asked: Vec<(&str, i64, f32)> = items
            .iter()
            .filter_map(|(key, _, portal)| {
                Some((key.as_str(), int(portal, 1)?, light_asked(portal)?))
            })
            .collect();
        asked.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let high = [(13, 2_125.0), (14, 6_100.0), (15, 10_000.0)];
        let mut official = vec![("a11", 13, 2_125.0), ("a11", 14, 6_100.0)];
        official.extend([("rt1", 15, 10_000.0), ("geode11", 12, 100.0)]);
        for key in ["f6", "h8", "l10", "geode11"] {
            official.extend(high.map(|(level, light)| (key, level, light)));
        }
        official.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert_eq!(asked, official);
        assert_eq!(asked.len(), 16);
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

    /// The install `TRV_INSTALL` names (a 103-457 one), if it is set and there.
    fn install() -> Option<Install> {
        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            eprintln!("TRV_INSTALL is not set: skipped");
            return None;
        };
        let root = std::path::PathBuf::from(root);
        if !root.join("manifest.txt").is_file() {
            eprintln!("no TRV install at {}: skipped", root.display());
            return None;
        }
        Some(Install::open(root).expect("the install opens"))
    }

    #[test]
    fn the_install_holds_every_key_and_node_of_the_atlas() {
        let Some(install) = install() else { return };
        let english = LanguageTable::load(&install, "en").unwrap();
        let tower = crate::protocol::RUN_SCENARIO.1;
        let items = items(&atlas_body());
        let keys = items
            .iter()
            .flat_map(|(_, _, portal)| [text(portal, 22), text(portal, 23)])
            .map(|key| key.expect("a name and a description").to_owned())
            .chain([tower, crate::protocol::TOWER_DISPLAY].map(str::to_owned));
        for key in keys {
            assert!(english.get(&key).is_some(), "{key}");
        }
        // The window's movie names every node of the window.
        let movie = install.read("ui/atlas.swf").unwrap();
        assert_eq!(&movie[..3], b"CWS", "a zlib-compressed movie");
        let mut names = Vec::new();
        flate2::read::ZlibDecoder::new(&movie[8..])
            .read_to_end(&mut names)
            .unwrap();
        // A name stands alone: no letter, digit or underscore on either side.
        let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
        for node in WINDOW_NODES {
            let len = node.len();
            let alone = names
                .windows(len + 2)
                .any(|at| &at[1..=len] == node.as_bytes() && !word(at[0]) && !word(at[len + 1]));
            assert!(alone, "{node}");
        }
    }

    use std::io::Read as _;
}

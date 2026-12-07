//! The recipe registry: every recipe the client knows, read the way the client reads it.
//!
//! FACT, the 103-457 exe: the client loads `prefabs/collections/collection_recipe` and, for each
//! recipe id of each of its groups, `prefabs/recipes/{id}` into a map keyed by that id
//! (`FUN_1405afd50`). A recipe file the collection does not name does not exist for the client,
//! and the loader names each recipe after its collection id. A recipe (`FUN_140839070`) holds its
//! ingredients (field 0) and results (field 1) as `RecipeItem`s, the seconds one item takes (2),
//! whether it needs a station (3) and unlocking (5; the authority gives every player the recipes
//! that do not, `FUN_1407599d0`), the live event it needs (9), its requirement (10, which 15
//! repeats), its reset kind and limit (13, 14), the most items one request makes (17) and the
//! effects the server runs at each item made (19 f0, `RecipeCompletionEffects`: a gearcraft's
//! choosers, `libretrv_world::gearcraft`). Its other fields change only what the client shows.
//!
//! OBSERVED, the 103-457 install (459 is the same): 6,596 recipe files (6,622 in 103-475), all
//! parsing to the end. A
//! requirement written as an object of several sections splits a recipe into 1, 3 or 5 top-level
//! sections, and no field number repeats across them, so they are read as one object. The
//! collection's root field 0 lists its groups, each its entries in field 3 with the recipe id in
//! field 0; it spells 67 ids in mixed case, where the files are lower case.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use super::catalog::{float, int, objects, strings, text};
use super::effects::{boolean, prefab_key};
use super::enums::repeat_increase_type;
use crate::binfab::{self, Field, Object, Value};
use crate::{Error, Install};

/// The recipe collection, which names every recipe the client loads.
pub const RECIPE_COLLECTION_PATH: &str = "prefabs/collections/collection_recipe.binfab";

/// The folder of the recipe files, one per id.
pub const RECIPE_DIR: &str = "prefabs/recipes";

/// A collectable reference: `{0 KCollectionType, 1 key}`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Collectable {
    /// Field 0, [`super::collection_type`]; −1 when unused.
    pub kind: i64,
    /// Field 1: its key.
    pub key: String,
}

impl Collectable {
    pub(super) fn read(object: &Object<'_>) -> Self {
        Self {
            kind: int(object, 0).unwrap_or(-1),
            key: text(object, 1),
        }
    }
}

/// An ingredient or a result (`RecipeItem`, FACT `FUN_140839830`).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct RecipeItem {
    /// Field 0: the prefab taken or made, relative to `prefabs/`; empty on a result that is no
    /// prefab.
    pub prefab: String,
    /// Field 1: how many.
    pub count: i64,
    /// Field 2: the claim a claim result grants.
    pub claim: String,
    /// Field 3: the collectable a collectable result grants.
    pub collectable: Collectable,
    /// Field 4, [`super::recipe_item_type`].
    pub kind: i64,
    /// Field 5: the title a title result grants, by the TitleService's id (FACT, the install's
    /// 198 title results: `recipe_title_class_knight_30` names `class_knight_30`, its field 0 the
    /// title's item for the window to show).
    pub title: String,
    /// Field 6: the factor [`RecipeItem::op`] applies for each craft counted.
    pub factor: f32,
    /// Field 7, [`repeat_increase_type`].
    pub op: i64,
}

impl RecipeItem {
    fn read(object: &Object<'_>) -> Self {
        Self {
            prefab: text(object, 0),
            count: int(object, 1).unwrap_or_default(),
            claim: text(object, 2),
            collectable: object
                .get(3)
                .and_then(Value::as_object)
                .map(Collectable::read)
                .unwrap_or_default(),
            kind: int(object, 4).unwrap_or_default(),
            title: text(object, 5),
            factor: float(object, 6).unwrap_or_default(),
            op: int(object, 7).unwrap_or_default(),
        }
    }

    /// Whether its count grows with the crafts counted.
    #[must_use]
    pub fn scales(&self) -> bool {
        self.op != repeat_increase_type::NONE
    }

    /// How many it takes once `steps` crafts are counted in its period (FACT, `FUN_14083a010`):
    /// the count plus or less `steps` times the factor (never below 0), or the count times the
    /// factor to the power `steps`, rounded.
    #[must_use]
    pub fn needed(&self, steps: u32) -> i64 {
        let (count, steps, factor) = (self.count as f64, f64::from(steps), f64::from(self.factor));
        let needed = match self.op {
            repeat_increase_type::SUM => count + steps * factor,
            repeat_increase_type::SUBSTRACT => (count - steps * factor).max(0.0),
            repeat_increase_type::MULTIPLY => (count * factor.powf(steps)).round(),
            _ => count,
        };
        needed as i64
    }
}

/// A requirement: a recipe's field 10, and the nodes a component 0x1DE lists (FACT,
/// `FUN_140758870` tests the player against it). A node is its type name (field 0), its failure
/// text (field 1, an object) and its type's own fields after them, numbered from 0 again
/// (OBSERVED, every node of the install's recipes and 0x1DE components): the sets list their
/// children in field 0, `recipe` holds its child in field 2. Kept as read, for the evaluator to
/// test by type.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Requirement {
    /// The type name, lower-cased (the install spells `PersonalObjective`, `ZoneLevel` and `Stat`
    /// both ways).
    pub kind: String,
    /// The type's own fields other than child requirements, by number, in file order.
    pub fields: Vec<(u64, Param)>,
    /// Its child requirements, in file order.
    pub children: Vec<Requirement>,
}

/// One of a [`Requirement`]'s own fields.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum Param {
    /// A whole number: a level's bounds and mode, a profession's index, a permission.
    Int(i64),
    /// A float: a profession's or a stat's bounds.
    Float(f32),
    /// A text: an objective's key.
    Text(String),
    /// Whole numbers: the class ids of `activeclass`.
    Ints(Vec<i64>),
    /// Texts: tags, biomes, titles.
    Texts(Vec<String>),
    /// Collectables: those of `hascollection`.
    Collectables(Vec<Collectable>),
}

impl Requirement {
    /// Reads a node from an object or a multi-section element; `None` when it names no type.
    #[must_use]
    pub fn read(value: &Value<'_>) -> Option<Self> {
        let fields: Vec<&Field<'_>> = value
            .as_sections()?
            .iter()
            .flat_map(|section| &section.fields)
            .collect();
        let kind = fields
            .first()
            .filter(|field| field.number == 0)?
            .value
            .as_str()?;
        let mut node = Self {
            kind: kind.to_ascii_lowercase(),
            ..Self::default()
        };
        // After the type name and the failure text.
        for field in fields.iter().skip(2) {
            let param = match &field.value {
                Value::Varint(_) | Value::Signed(_) => field.value.as_zigzag().map(Param::Int),
                Value::Fixed32(bits) => Some(Param::Float(f32::from_bits(*bits))),
                Value::Bytes(_) => field
                    .value
                    .as_str()
                    .map(|text| Param::Text(text.to_owned())),
                Value::Vector { items, .. } => node.read_list(items),
                Value::Object(_) | Value::Sections(_) => {
                    node.children.extend(Self::read(&field.value));
                    None
                }
                _ => None,
            };
            node.fields.extend(param.map(|param| (field.number, param)));
        }
        Some(node)
    }

    /// A list field: child requirements, kept as children, or texts, numbers or collectables.
    fn read_list(&mut self, items: &[Value<'_>]) -> Option<Param> {
        let children: Vec<Self> = items.iter().filter_map(Self::read).collect();
        if !children.is_empty() {
            self.children.extend(children);
            return None;
        }
        if let Some(texts) = items.iter().map(Value::as_str).collect::<Option<Vec<_>>>() {
            return Some(Param::Texts(texts.into_iter().map(str::to_owned).collect()));
        }
        if let Some(ints) = items
            .iter()
            .map(Value::as_zigzag)
            .collect::<Option<Vec<_>>>()
        {
            return Some(Param::Ints(ints));
        }
        let collectables = items
            .iter()
            .filter_map(|item| item.as_sections()?.first())
            .map(Collectable::read);
        Some(Param::Collectables(collectables.collect()))
    }

    /// The requirements of an interaction requirement component 0x1DE's `body`: its fields 0 and
    /// 1, every one of which must pass (FACT, `FUN_1407354b0`).
    #[must_use]
    pub fn list(body: &[u8]) -> Vec<Self> {
        let root = merged(body);
        [0, 1]
            .into_iter()
            .filter_map(|number| root.get(number)?.as_items())
            .flatten()
            .filter_map(Self::read)
            .collect()
    }

    /// Its own field `number`.
    #[must_use]
    pub fn param(&self, number: u64) -> Option<&Param> {
        self.fields
            .iter()
            .find(|(at, _)| *at == number)
            .map(|(_, param)| param)
    }
}

/// One recipe (module docs).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Recipe {
    /// Its id as the collection spells it, which goes on the wire.
    pub id: String,
    /// Field 0: the ingredients of one item.
    pub inputs: Vec<RecipeItem>,
    /// Field 1: the results of one item.
    pub results: Vec<RecipeItem>,
    /// Field 2: the seconds one item takes, before the player's crafting speed.
    pub seconds: f32,
    /// Field 3: whether it needs a station; one that does not and has no profession is crafted
    /// anywhere (FACT, `FUN_140758490`).
    pub needs_station: bool,
    /// Field 5: whether it needs unlocking; every player knows those that do not.
    pub needs_unlock: bool,
    /// Field 9: the event it needs; empty for none. The client lists it while the world's
    /// component 0x2FA holds that event, live or past ([`Recipe::live_only`]; FACT,
    /// `FUN_1407586d0`).
    pub event: String,
    /// Field 11: whether its event must be live, in 0x2FA's map of the events on now; without
    /// it, an event 0x2FA holds anywhere does (FACT, `FUN_1407586d0`: `FUN_14069ce10` against
    /// `FUN_14069cf50`).
    pub live_only: bool,
    /// Field 10: what the player must meet; `None` for the type `null`.
    pub requirement: Option<Requirement>,
    /// Field 13, its `KResetType`: the period its limit counts over (FACT, the table at
    /// `0x141351400`: 0 none, 1 daily, 2 weekly, 4 a season, among others).
    pub reset: i64,
    /// Field 14: the crafts allowed in each period.
    pub limit: i64,
    /// Field 17: the most items one request makes.
    pub batch_max: i64,
    /// Field 19 f0: the effects each item made runs, by path ([`super::prefab_key`]); a
    /// gearcraft's three (FACT, the install's 72 gear recipes).
    pub completion: Vec<String>,
    /// Field 19 f1: the effects each item made runs on its station, by path (INFERRED from what
    /// they are: the June 2026 sad book's put `sadbookread` on it, which the same recipe's
    /// `recipe` requirement asks its station not to hold, then make it cry and despawn; the Depths
    /// benches' summon invaders around it; 65 of the 103-475 install's recipes).
    pub station_completion: Vec<String>,
}

impl Recipe {
    /// Parses a recipe file; its id is left empty, for the registry to name it.
    #[must_use]
    pub fn parse(data: &[u8]) -> Self {
        let root = merged(data);
        Self {
            id: String::new(),
            inputs: objects(&root, 0).map(RecipeItem::read).collect(),
            results: objects(&root, 1).map(RecipeItem::read).collect(),
            seconds: float(&root, 2).unwrap_or_default(),
            needs_station: boolean(&root, 3, false),
            needs_unlock: boolean(&root, 5, false),
            event: text(&root, 9),
            live_only: boolean(&root, 11, false),
            requirement: root
                .get(10)
                .and_then(Requirement::read)
                .filter(|requirement| requirement.kind != "null"),
            reset: int(&root, 13).unwrap_or_default(),
            limit: int(&root, 14).unwrap_or_default(),
            batch_max: int(&root, 17).unwrap_or(1),
            completion: completion_effects(&root, 0),
            station_completion: completion_effects(&root, 1),
        }
    }

    /// Whether an ingredient's count grows with the crafts counted.
    #[must_use]
    pub fn scales(&self) -> bool {
        self.inputs.iter().any(RecipeItem::scales)
    }
}

/// The paths of field 19's list `number` of a recipe's `root` ([`super::prefab_key`]).
fn completion_effects(root: &Object<'_>, number: u64) -> Vec<String> {
    let effects = root.get(19).and_then(Value::as_object);
    let paths = effects.map(|effects| strings(effects, number));
    paths.map_or_else(Vec::new, |paths| {
        paths.iter().map(|path| prefab_key(path)).collect()
    })
}

/// The sections of a header-less file or a component body read as one object, their fields in
/// order.
pub(super) fn merged(data: &[u8]) -> Object<'_> {
    Object {
        fields: binfab::parse_sections(data)
            .sections
            .into_iter()
            .flat_map(|section| section.fields)
            .collect(),
    }
}

/// The groups of a collection table (`prefabs/collections/collection_<kind>`, the recipes' among
/// them): each group's name and the keys of its entries, in file order (module docs).
#[must_use]
pub fn collection_groups(collection: &[u8]) -> Vec<(String, Vec<String>)> {
    let doc = binfab::parse_sections(collection);
    let groups = doc.root().into_iter().flat_map(|root| objects(root, 0));
    let keys = |group| objects(group, 3).map(|entry| text(entry, 0)).collect();
    groups.map(|group| (text(group, 0), keys(group))).collect()
}

/// The recipe registry (module docs).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct RecipeBook {
    /// The recipes by lower-cased id.
    recipes: BTreeMap<String, Recipe>,
    /// The ids of those that need no unlocking, in lower-cased id order.
    defaults: Vec<String>,
    /// The reset kinds their limits count over, field 13's values other than 0, in order.
    resets: Vec<i64>,
    /// The collection's groups by name (field 0), each the lower-cased ids of its recipes.
    groups: BTreeMap<String, BTreeSet<String>>,
    /// Each lower-cased result of a recipe with completion effects (field 19), with the
    /// lower-cased id of the first such recipe that makes it.
    completing: BTreeMap<String, String>,
}

impl RecipeBook {
    /// Reads [`RECIPE_COLLECTION_PATH`] and every file of [`RECIPE_DIR`] ([`RecipeBook::parse`]).
    ///
    /// # Errors
    ///
    /// [`Error`] when the collection is missing or a file cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        let collection = install.read(RECIPE_COLLECTION_PATH)?;
        let mut files = BTreeMap::new();
        for (entry, data) in install.scan(install.entries_in_dir(RECIPE_DIR)) {
            if let Some(name) = entry.name().strip_suffix(".binfab") {
                files.insert(name.to_ascii_lowercase(), Recipe::parse(&data?));
            }
        }
        Ok(Self::parse(&collection, files))
    }

    /// The registry of a recipe collection: each id it names, the first spelling kept, with the
    /// recipe of `files` (by lower-cased file name) it names, and its groups. An id with no file
    /// is left out, and so is a file no id names.
    #[must_use]
    pub fn parse(collection: &[u8], mut files: BTreeMap<String, Recipe>) -> Self {
        let groups = collection_groups(collection);
        let ids = groups.iter().flat_map(|(_, ids)| ids.iter().cloned());
        let book = Self::from_recipes(ids.filter_map(|id| {
            let mut recipe = files.remove(&id.to_ascii_lowercase())?;
            recipe.id = id;
            Some(recipe)
        }));
        groups
            .into_iter()
            .fold(book, |book, (name, ids)| book.with_group(&name, ids))
    }

    /// It with the recipes of `ids` it holds (ASCII case ignored) in the group `name`, which a
    /// stash draws from ([`RecipeBook::group`]).
    #[must_use]
    pub fn with_group(mut self, name: &str, ids: impl IntoIterator<Item = String>) -> Self {
        let group = self.groups.entry(name.to_owned()).or_default();
        let held = ids
            .into_iter()
            .map(|id| id.to_ascii_lowercase())
            .filter(|id| self.recipes.contains_key(id));
        group.extend(held);
        self
    }

    /// A registry of these recipes, each named by its id; of two with one lower-cased id, the
    /// first is kept.
    #[must_use]
    pub fn from_recipes(recipes: impl IntoIterator<Item = Recipe>) -> Self {
        let mut book = BTreeMap::new();
        for recipe in recipes {
            book.entry(recipe.id.to_ascii_lowercase()).or_insert(recipe);
        }
        let defaults = book
            .values()
            .filter(|recipe| !recipe.needs_unlock)
            .map(|recipe| recipe.id.clone())
            .collect();
        let resets: BTreeSet<i64> = book.values().map(|recipe| recipe.reset).collect();
        let mut completing = BTreeMap::new();
        for (id, recipe) in book
            .iter()
            .filter(|(_, recipe)| !recipe.completion.is_empty())
        {
            for made in &recipe.results {
                let made = made.prefab.to_ascii_lowercase();
                completing.entry(made).or_insert_with(|| id.clone());
            }
        }
        Self {
            recipes: book,
            defaults,
            resets: resets.into_iter().filter(|&kind| kind != 0).collect(),
            groups: BTreeMap::new(),
            completing,
        }
    }

    /// The recipe of `id` (ASCII case ignored).
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Recipe> {
        self.recipes.get(&id.to_ascii_lowercase())
    }

    /// The first recipe, in lower-cased id order, with completion effects (field 19) whose
    /// results name the item at `prefab` (ASCII case ignored).
    #[must_use]
    pub fn completing(&self, prefab: &str) -> Option<&Recipe> {
        let id = self.completing.get(&prefab.to_ascii_lowercase())?;
        self.recipes.get(id)
    }

    /// The ids of the recipes every player knows (those that need no unlocking), as the
    /// collection spells them.
    #[must_use]
    pub fn defaults(&self) -> &[String] {
        &self.defaults
    }

    /// The recipes of the group `name`, in lower-cased id order; none for a group the
    /// collection does not name.
    pub fn group(&self, name: &str) -> impl Iterator<Item = &Recipe> {
        let ids = self.groups.get(name).into_iter().flatten();
        ids.filter_map(|id| self.recipes.get(id))
    }

    /// The reset kinds of the recipes' limits (field 13), each once, in order.
    #[must_use]
    pub fn resets(&self) -> &[i64] {
        &self.resets
    }

    /// Every recipe, in lower-cased id order.
    pub fn iter(&self) -> impl Iterator<Item = &Recipe> {
        self.recipes.values()
    }

    /// Number of recipes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.recipes.len()
    }

    /// Whether there are none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.recipes.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binfab::testing::{field, int, obj, string};
    use crate::binfab::{Element, encode_sections};
    use crate::tables::{collection_type, recipe_item_type};

    fn list(number: u64, items: Vec<Value<'static>>) -> Field<'static> {
        let element = items.first().map_or(Element::Composite(2), Value::element);
        field(
            number,
            Value::Vector {
                items,
                element,
                header_extra: 0,
            },
        )
    }

    fn item(prefab: &'static str, count: i64, op: i64, factor: f32) -> Value<'static> {
        let factor = field(6, Value::Fixed32(factor.to_bits()));
        obj(vec![string(0, prefab), int(1, count), factor, int(7, op)])
    }

    /// A requirement node as a set lists it: its fields in one section, then an empty one.
    fn node(kind: &'static str, own: Vec<Field<'static>>) -> Value<'static> {
        let mut fields = vec![string(0, kind), field(1, obj(vec![string(0, "")]))];
        fields.extend(own);
        Value::Sections(vec![Object { fields }, Object::default()])
    }

    #[test]
    fn a_recipe_file_reads_as_its_fields() {
        // Two sections, as a recipe with a requirement is written: 20 shards (5 more for each
        // craft counted) and 3 primal blocks make a pet, 2.5 s an item, 4 a day, at most 9,999 a
        // request, for a player at class level 30.
        let level = node("ClassLevel", vec![int(0, 30)]);
        let pet = obj(vec![
            field(
                3,
                obj(vec![int(0, collection_type::PET), string(1, "pet_zq")]),
            ),
            int(4, recipe_item_type::COLLECTABLE),
        ]);
        let shards = item("item/crafting/shard_zq", 20, repeat_increase_type::SUM, 5.0);
        let data = encode_sections(&[
            Object {
                fields: vec![
                    list(
                        0,
                        vec![shards, item("placeable/block/primal/zq", 3, 0, 0.0)],
                    ),
                    list(1, vec![pet]),
                    field(2, Value::Fixed32(2.5f32.to_bits())),
                    int(5, 1),
                    field(10, node("SetAll", vec![list(0, vec![level])])),
                ],
            },
            Object {
                fields: vec![int(13, 1), int(14, 4), int(17, 9_999)],
            },
        ]);
        let recipe = Recipe::parse(&data);
        let counts: Vec<_> = recipe
            .inputs
            .iter()
            .map(|input| (input.count, input.needed(2)))
            .collect();
        assert_eq!(counts, [(20, 30), (3, 3)]);
        assert_eq!(recipe.inputs[1].prefab, "placeable/block/primal/zq");
        assert!(recipe.scales());
        let pet = &recipe.results[0];
        assert_eq!(
            (pet.kind, pet.collectable.kind),
            (recipe_item_type::COLLECTABLE, collection_type::PET)
        );
        assert_eq!(pet.collectable.key, "pet_zq");
        assert_eq!(
            (recipe.seconds, recipe.needs_station, recipe.needs_unlock),
            (2.5, false, true)
        );
        assert_eq!(
            (recipe.reset, recipe.limit, recipe.batch_max),
            (1, 4, 9_999)
        );
        let requirement = recipe.requirement.expect("a requirement");
        assert_eq!(
            (requirement.kind.as_str(), requirement.children.len()),
            ("setall", 1)
        );
        assert_eq!(requirement.children[0].kind, "classlevel");
        assert_eq!(requirement.children[0].param(0), Some(&Param::Int(30)));
    }

    #[test]
    fn the_registry_holds_the_collections_recipes_that_have_a_file() {
        let group = |name, ids: [&'static str; 2]| {
            let ids = ids.map(|id| obj(vec![string(0, id)])).to_vec();
            obj(vec![string(0, name), list(3, ids)])
        };
        let collection = encode_sections(&[Object {
            fields: vec![list(
                0,
                vec![
                    group("Zq One", ["recipe_Zq_Mixed", "recipe_locked"]),
                    group("Zq Two", ["recipe_no_file", "RECIPE_LOCKED"]),
                ],
            )],
        }]);
        let file = |needs_unlock| Recipe {
            needs_unlock,
            ..Recipe::default()
        };
        let files = BTreeMap::from([
            ("recipe_zq_mixed".to_owned(), file(false)),
            ("recipe_locked".to_owned(), file(true)),
            ("recipe_unnamed".to_owned(), file(false)),
        ]);
        let book = RecipeBook::parse(&collection, files);
        let ids: Vec<_> = book.iter().map(|recipe| recipe.id.as_str()).collect();
        assert_eq!(ids, ["recipe_locked", "recipe_Zq_Mixed"]);
        assert_eq!(
            book.get("RECIPE_ZQ_MIXED").map(|r| r.id.as_str()),
            Some("recipe_Zq_Mixed")
        );
        assert!(book.get("recipe_no_file").is_none() && book.get("recipe_unnamed").is_none());
        assert_eq!(book.defaults(), ["recipe_Zq_Mixed"]);
        let two: Vec<_> = book.group("Zq Two").map(|r| r.id.as_str()).collect();
        assert_eq!(two, ["recipe_locked"]);
    }
}

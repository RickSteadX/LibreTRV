//! Gardening's tables (the gardening design, target/agents/notes/gardening/design-final.md: its
//! section 12, its rules R1 to R22 in section 1; FACT, the 103-457 exe and install): the block
//! tables of the three plant kinds, the seed and plant items' placements, the upkeep interactives
//! and the period rules the client works its timers out by.
//!
//! - `prefabs/blocks/sprouts` (kind 62): per seed its grow time in seconds and its outcomes, each
//!   a light range, a cell `[kind, 0, value]` or a path, and a weight (R3, R4).
//! - `prefabs/blocks/gardening` (kind 64): per plant, in its third section, the period kind, the
//!   waterings needed (again after a harvest when f10 ≥ 0), the lifetime in periods, the harvest
//!   list and whether one harvest ends it (R5; FACT `FUN_14055c360`).
//! - `prefabs/blocks/plants` (kind 63): per plant the loot tag its break gives (f5).
//!
//! The three roots are `{0: kind, 1: rows}` and each row is several sections, so they are read
//! as tables ([`binfab::parse_table`]): the general grammar loses the last row of the latter two.
//!
//! A seed (`item/plantseed/*`) or plant item (`plant/*`) places through 0x64 as other block items
//! do ([`super::placement`]); its material's field 2 is the cell's body, which goes to the client
//! as it stands (R1, R8). A kind-64 body has two sections (FACT `FUN_140559fa0`); the grammar reads
//! a field's object as one, so the second's fields follow field 2 in the material, numbered anew,
//! and the 0x64 section's own fields from f3 on follow in a section of their own.

use serde::Serialize;

use super::catalog::{float, objects, text};
use super::effects::{boolean, double, floats, paths, prefab_key, whole, wholes};
use super::items::PLACEMENT_COMPONENT;
use super::recipes::Requirement;
use super::stations::INTERACTION_REQUIREMENT_COMPONENT;
use crate::binfab::{self, Document, Object, Value};
use crate::{Error, Install};

/// The sprouts' block table.
pub const SPROUTS_PATH: &str = "prefabs/blocks/sprouts.binfab";
/// The garden plants' block table.
pub const GARDENING_PATH: &str = "prefabs/blocks/gardening.binfab";
/// The resource plants' block table.
pub const PLANTS_PATH: &str = "prefabs/blocks/plants.binfab";
/// Where the seed items live.
pub const SEED_PREFABS: &str = "prefabs/item/plantseed/";
/// Where the plant items and the upkeep interactives live.
pub const PLANT_PREFABS: &str = "prefabs/plant/";
/// The sprout's block kind, which every seed places (FACT, R1: every seed's 0x64 material f0, 158
/// of 158 on 103-457).
pub const SPROUT_KIND: i64 = 62;
/// The gardening plant, `GardeningInteractable` (index 0x1D1; FACT `FUN_14067f8a0`).
pub const UPKEEP_COMPONENT: u64 = 0x3A2;
/// The gardening effect (index 0x1D2; FACT `FUN_14067ee90`).
pub const GARDENING_COMPONENT: u64 = 0x3A4;
/// The watering can's use (index 0x1D7; FACT `FUN_140680ae0`).
pub const WATERING_CAN_COMPONENT: u64 = 0x3AE;
/// The Insta-Grower's use (FACT, the install: `item/consumable/instagrower`).
pub const INSTA_GROWER_COMPONENT: u64 = 0x1C6;
/// A thrown sponge's pick-up, on the four `item/sponge/*_explosion` prefabs alone (index 208;
/// FACT, the 103-457 install).
pub const SPONGE_COMPONENT: u64 = 0x1A0;

/// A day in milliseconds.
const DAY: i64 = 86_400_000;
/// The day starts at 11:00 in the zone the exe names "UTC" (FACT `FUN_140588480`, R7).
pub const DAY_START: i64 = 11 * 3_600_000;
/// Days from 1601-01-01, the exe's FILETIME epoch, to 1970-01-01 (R6).
const FILETIME_DAYS: i64 = 134_774;

/// `KGardeningUpkeepType`, its values 0 to 7 in this order (FACT, names `0x1410ea5c0`, lengths
/// `FUN_1407dd430`, starts `FUN_1407dd0f0`; R6). Once and Wild have no period.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Period {
    Once,
    Minute,
    Hourly,
    Daily,
    Weekly,
    TwoDay,
    ThreeDay,
    Wild,
}

impl Period {
    /// The period of the kind `kind`; `None` for −1 (no gardening) or an unknown kind.
    #[must_use]
    pub fn of(kind: i64) -> Option<Self> {
        let all = [
            Self::Once,
            Self::Minute,
            Self::Hourly,
            Self::Daily,
            Self::Weekly,
            Self::TwoDay,
            Self::ThreeDay,
            Self::Wild,
        ];
        all.get(usize::try_from(kind).ok()?).copied()
    }

    /// Its length in milliseconds; 0 for Once and Wild.
    #[must_use]
    pub fn length(self) -> i64 {
        match self {
            Self::Once | Self::Wild => 0,
            Self::Minute => 60_000,
            Self::Hourly => 3_600_000,
            Self::Daily => DAY,
            Self::Weekly => 7 * DAY,
            Self::TwoDay => 2 * DAY,
            Self::ThreeDay => 3 * DAY,
        }
    }

    /// The start of the period holding `at` (Unix ms): the minute or hour cut; the day start;
    /// Monday's day start (INFERRED, as crafting's weekly reset); the day start moved back whole
    /// days until its FILETIME day number divides by 2 or 3 (FACT, the asm at 0x1407dd25f). 0 for
    /// Once and Wild.
    #[must_use]
    pub fn start(self, at: i64) -> i64 {
        let day = (at - DAY_START).div_euclid(DAY);
        let on = |day: i64| day * DAY + DAY_START;
        match self {
            Self::Once | Self::Wild => 0,
            Self::Minute | Self::Hourly => at - at.rem_euclid(self.length()),
            Self::Daily => on(day),
            // 1970-01-05 was a Monday.
            Self::Weekly => on(day - (day - 4).rem_euclid(7)),
            Self::TwoDay => on(day - (day + FILETIME_DAYS).rem_euclid(2)),
            Self::ThreeDay => on(day - (day + FILETIME_DAYS).rem_euclid(3)),
        }
    }
}

/// One outcome of a sprout (R3).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Outcome {
    /// f0 and f1: the least and most light it grows under, bytes R, G, B and S (sunlight, the low
    /// byte), each 0 to 15 (R4, INFERRED).
    pub light: [u32; 2],
    /// f2: the cell it becomes, `[kind, 0, value]`.
    pub cell: Vec<i64>,
    /// f3: the plant or block item it becomes, empty where the cell says.
    pub path: String,
    /// f4: its weight.
    pub weight: f32,
}

/// A row of `prefabs/blocks/sprouts`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Sprout {
    /// s0 f0: the seed.
    pub seed: String,
    /// s1 f1: the seconds it grows for (INFERRED, "Sprouts in {0}").
    pub seconds: i64,
    /// s1 f2.
    pub outcomes: Vec<Outcome>,
}

/// A row of `prefabs/blocks/gardening`, its third section (R5; defaults FACT `FUN_14055bcb0`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GardenPlant {
    /// s0 f0: the plant.
    pub plant: String,
    /// f0: the period kind; `None` for no gardening.
    pub period: Option<Period>,
    /// f1 (default 3): the waterings needed.
    pub waterings: i64,
    /// f10 (default −1): the waterings needed once harvested, used when ≥ 0.
    pub again: i64,
    /// f2 (default 6): the lifetime in periods.
    pub lifetime: f32,
    /// f3: the harvest list, each loot tag with its chance.
    pub harvest: Vec<(String, f32)>,
    /// f6: a harvest ends it.
    pub single: bool,
}

/// A row of `prefabs/blocks/plants`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResourcePlant {
    /// s0 f0: the plant.
    pub plant: String,
    /// s1 f5: the loot tag its break gives (INFERRED, the exe's `LootTag`).
    pub tag: String,
}

/// A seed or plant item's placement (module docs).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlantItem {
    /// The item, relative to `prefabs/`.
    pub path: String,
    /// The material's f0: the block kind, 62 a seed's, 63 or 64 a plant's.
    pub kind: i64,
    /// The material's f1: the cell's value (256 on some seeds, UNKNOWN meaning).
    pub value: i64,
    /// 0x64 s1 f4: where the client refuses it (R2: bit 1 outside a group-access location); read
    /// from the last section holding an f4, as a kind-64 body pushes it into a third (module docs).
    pub refusals: i64,
    /// The material's f2: the cell's body, every section with its END.
    pub body: Vec<u8>,
}

/// An upkeep interactive's 0x3A2 (R18).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Upkeep {
    /// The interactive, relative to `prefabs/`.
    pub path: String,
    /// f0: what waters it, by how much.
    pub waters: Vec<(String, i64)>,
    /// f1: what fills it to the need, whatever the period.
    pub fills: Vec<String>,
    /// Its 0x1DE: what a player must meet to water it by an amount (FACT `FUN_140680f50`).
    pub requirements: Vec<Requirement>,
}

/// A watering can's 0x3AE (R20; FACT `FUN_140680640`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct WateringCan {
    /// s1 f0: how long it is held, in seconds.
    pub hold: f64,
    /// s2 f1: its box's offset from the user, turned by the user's yaw.
    pub offset: [f32; 3],
    /// s2 f7: its box's whole size, not turned.
    pub size: [f32; 3],
    /// s2 f6: a use takes one.
    pub used_up: bool,
}

/// The Insta-Grower's 0x1C6.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct InstaGrower {
    /// s1 f0: how long it is held, in seconds.
    pub hold: f64,
    /// s2 f2: how far from the user it reaches, in blocks.
    pub radius: f32,
    /// s2 f4: the block kind it finishes.
    pub kind: i64,
}

/// A 0x3A4's own section: every period its 0x1B0 finds plants, and waters or harvests them.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Gardening {
    /// s1 f3: the period in seconds.
    pub period: f32,
    /// s1 f4: it harvests, else it waters.
    pub harvests: bool,
}

impl WateringCan {
    pub(super) fn read(doc: &Document<'_>) -> Self {
        let (hold, area) = hold_and_area(doc);
        Self {
            hold,
            offset: floats(area, 1, [0.0; 3]),
            size: floats(area, 7, [0.0; 3]),
            used_up: boolean(area, 6, false),
        }
    }
}

impl InstaGrower {
    pub(super) fn read(doc: &Document<'_>) -> Self {
        let (hold, area) = hold_and_area(doc);
        Self {
            hold,
            radius: float(area, 2).unwrap_or(0.0),
            kind: whole(area, 4).unwrap_or(0),
        }
    }
}

impl Gardening {
    pub(super) fn read(own: &Object<'_>) -> Self {
        Self {
            period: float(own, 3).unwrap_or(0.0),
            harvests: boolean(own, 4, false),
        }
    }
}

/// A 0x1A0: the liquid a thrown sponge takes about where it lands (FACT, the install: 0.3, one
/// liquid, its flowing kind and 179 on each of the four sponges).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Sponge {
    /// f0: how near a cell it takes lies, in blocks (INFERRED: a distance in blocks, U18).
    pub radius: f32,
    /// f1: the liquid kinds it takes as they are (19 water, 67 lava, 70 plasma, 80 chocolate).
    pub liquids: Vec<i64>,
    /// f2: the kinds it takes as one of those, `[kind, liquid]`.
    pub taken_as: Vec<(i64, i64)>,
}

impl Sponge {
    pub(super) fn read(own: &Object<'_>) -> Self {
        let pairs = own.items(2).unwrap_or_default().iter();
        let pair = |pair: &Value<'_>| match pair.as_items()? {
            [kind, liquid] => Some((kind.as_zigzag()?, liquid.as_zigzag()?)),
            _ => None,
        };
        Self {
            radius: float(own, 0).unwrap_or(0.0),
            liquids: wholes(own, 1),
            taken_as: pairs.filter_map(pair).collect(),
        }
    }

    /// The liquid it takes a cell of `kind` as, `None` for a kind it leaves.
    #[must_use]
    pub fn liquid_of(&self, kind: i64) -> Option<i64> {
        let taken = self.taken_as.iter().find(|(of, _)| *of == kind);
        let own = self.liquids.contains(&kind).then_some(kind);
        own.or(taken.map(|(_, liquid)| *liquid))
    }
}

/// A channelled use's hold (s1 f0, as 0x170's) and its own section, s2.
fn hold_and_area<'d, 'a>(doc: &'d Document<'a>) -> (f64, &'d Object<'a>) {
    static EMPTY: Object<'static> = Object { fields: Vec::new() };
    let hold = (doc.sections.get(1)).and_then(|s1| double(s1, 0));
    (hold.unwrap_or(0.0), doc.sections.get(2).unwrap_or(&EMPTY))
}

/// The gardening tables of an install (module docs), the block tables in file order.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Plants {
    /// `prefabs/blocks/sprouts`.
    pub sprouts: Vec<Sprout>,
    /// `prefabs/blocks/gardening`.
    pub gardens: Vec<GardenPlant>,
    /// `prefabs/blocks/plants`.
    pub plants: Vec<ResourcePlant>,
    /// The seed and plant items that place something, by path.
    pub items: Vec<PlantItem>,
    /// The upkeep interactives, by path.
    pub upkeep: Vec<Upkeep>,
}

impl Plants {
    /// Reads the three block tables and the prefabs under [`SEED_PREFABS`] and [`PLANT_PREFABS`].
    ///
    /// # Errors
    ///
    /// [`Error`] when an archive entry cannot be read, or [`Error::Malformed`] when a table does
    /// not read to its end.
    pub fn load(install: &Install) -> Result<Self, Error> {
        let read = |path| install.read(path);
        let mut plants = Self {
            sprouts: table(SPROUTS_PATH, &read(SPROUTS_PATH)?, Sprout::read)?,
            gardens: table(GARDENING_PATH, &read(GARDENING_PATH)?, GardenPlant::read)?,
            plants: table(PLANTS_PATH, &read(PLANTS_PATH)?, ResourcePlant::read)?,
            ..Self::default()
        };
        for dir in [SEED_PREFABS, PLANT_PREFABS] {
            for (entry, data) in install.scan(install.entries(&format!("{dir}**.binfab"))?) {
                plants.read_prefab(entry.path(), &data?);
            }
        }
        plants.items.sort_by(|a, b| a.path.cmp(&b.path));
        plants.upkeep.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(plants)
    }

    /// Adds what the prefab `data` at `path` places and its 0x3A2.
    pub fn read_prefab(&mut self, path: &str, data: &[u8]) {
        let Ok(entity) = binfab::parse_entity(data) else {
            return;
        };
        let path = prefab_key(path);
        if let Some(item) = entity.component(PLACEMENT_COMPONENT) {
            self.items.extend(PlantItem::read(&path, item));
        }
        if let Some(upkeep) = entity.component(UPKEEP_COMPONENT) {
            let doc = binfab::parse_sections(upkeep);
            let s0 = doc.root().cloned().unwrap_or_default();
            self.upkeep.push(Upkeep {
                path,
                waters: objects(&s0, 0)
                    .map(|source| (prefab_key(&text(source, 0)), whole(source, 1).unwrap_or(0)))
                    .collect(),
                fills: paths(&s0, 1),
                requirements: (entity.component(INTERACTION_REQUIREMENT_COMPONENT))
                    .map(Requirement::list)
                    .unwrap_or_default(),
            });
        }
    }

    /// The sprout row of `seed`.
    #[must_use]
    pub fn sprout(&self, seed: &str) -> Option<&Sprout> {
        find(&self.sprouts, seed, |row| &row.seed)
    }

    /// The garden row of `plant`.
    #[must_use]
    pub fn garden(&self, plant: &str) -> Option<&GardenPlant> {
        find(&self.gardens, plant, |row| &row.plant)
    }

    /// The resource plant row of `plant`.
    #[must_use]
    pub fn plant(&self, plant: &str) -> Option<&ResourcePlant> {
        find(&self.plants, plant, |row| &row.plant)
    }

    /// The seed or plant item at `path`.
    #[must_use]
    pub fn item(&self, path: &str) -> Option<&PlantItem> {
        find(&self.items, path, |item| &item.path)
    }

    /// The upkeep interactive at `path`.
    #[must_use]
    pub fn upkeep(&self, path: &str) -> Option<&Upkeep> {
        find(&self.upkeep, path, |upkeep| &upkeep.path)
    }
}

/// The row of `rows` whose `key_of` is `key`'s [`prefab_key`].
fn find<'a, T>(rows: &'a [T], key: &str, key_of: fn(&T) -> &String) -> Option<&'a T> {
    let key = prefab_key(key);
    rows.iter().find(|row| *key_of(row) == key)
}

/// The rows of a block table `{0: kind, 1: rows}`, each read from its sections by `read`.
fn table<T>(path: &str, data: &[u8], read: fn(&[Object<'_>]) -> T) -> Result<Vec<T>, Error> {
    let doc = binfab::parse_table(data);
    let rows = doc.root().and_then(|root| root.items(1));
    match (doc.failure, rows) {
        (None, Some(rows)) => Ok(rows
            .iter()
            .filter_map(Value::as_sections)
            .map(read)
            .collect()),
        (failure, _) => Err(Error::Malformed {
            path: path.to_owned(),
            reason: failure.map_or("no rows in root field 1".to_owned(), |f| f.to_string()),
        }),
    }
}

/// The key in a row's first section.
fn key(sections: &[Object<'_>]) -> String {
    sections
        .first()
        .map_or_else(String::new, |s0| prefab_key(&text(s0, 0)))
}

impl Sprout {
    fn read(sections: &[Object<'_>]) -> Self {
        let empty = Object::default();
        let s1 = sections.get(1).unwrap_or(&empty);
        let light = |outcome: &Object<'_>, n| match outcome.get(n) {
            Some(Value::Fixed32(bits)) => *bits,
            _ => 0,
        };
        Self {
            seed: key(sections),
            seconds: whole(s1, 1).unwrap_or(0),
            outcomes: objects(s1, 2)
                .map(|outcome| Outcome {
                    light: [light(outcome, 0), light(outcome, 1)],
                    cell: wholes(outcome, 2),
                    path: prefab_key(&text(outcome, 3)),
                    weight: float(outcome, 4).unwrap_or(0.0),
                })
                .collect(),
        }
    }
}

impl GardenPlant {
    fn read(sections: &[Object<'_>]) -> Self {
        let empty = Object::default();
        let s2 = sections.get(2).unwrap_or(&empty);
        Self {
            plant: key(sections),
            period: Period::of(whole(s2, 0).unwrap_or(-1)),
            waterings: whole(s2, 1).unwrap_or(3),
            again: whole(s2, 10).unwrap_or(-1),
            lifetime: float(s2, 2).unwrap_or(6.0),
            harvest: objects(s2, 3)
                .map(|entry| (text(entry, 0), float(entry, 1).unwrap_or(0.0)))
                .collect(),
            single: boolean(s2, 6, false),
        }
    }
}

impl ResourcePlant {
    fn read(sections: &[Object<'_>]) -> Self {
        Self {
            plant: key(sections),
            tag: sections.get(1).map(|s1| text(s1, 5)).unwrap_or_default(),
        }
    }
}

impl PlantItem {
    /// The placement of the 0x64 `body` of the item at `path`; `None` when it places nothing.
    fn read(path: &str, body: &[u8]) -> Option<Self> {
        let doc = binfab::parse_sections(body);
        let material = (doc.sections.iter()).find_map(|section| section.get(0)?.as_object())?;
        let mut cell = Vec::new();
        if let Some(at) = material.fields.iter().position(|field| field.number == 2) {
            if let Some(first) = material.fields[at].value.as_object() {
                binfab::encode_object(first, &mut cell);
            }
            let rest = &material.fields[at + 1..];
            if rest.first().is_some_and(|field| field.number <= 2) {
                let second = Object {
                    fields: rest.to_vec(),
                };
                binfab::encode_object(&second, &mut cell);
            }
        }
        let refusals = doc.sections.iter().rev().find_map(|s| whole(s, 4));
        Some(Self {
            path: path.to_owned(),
            kind: whole(material, 0).unwrap_or(0),
            value: whole(material, 1).unwrap_or(0),
            refusals: refusals.unwrap_or(0),
            body: cell,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::effects::tests::{
        body, field, int, object, objects_of, prefab, real, string,
    };
    use super::*;
    use crate::binfab::{Element, Field, encode_sections};

    /// A table `{0: kind, 1: rows}` of multi-section rows.
    fn table_of(kind: i64, rows: Vec<Vec<Vec<Field<'static>>>>) -> Vec<u8> {
        let rows = rows.into_iter().map(|sections| {
            Value::Sections(
                sections
                    .into_iter()
                    .map(|fields| Object { fields })
                    .collect(),
            )
        });
        let rows = Value::Vector {
            items: rows.collect(),
            element: Element::Composite(2),
            header_extra: 0,
        };
        encode_sections(&[Object {
            fields: vec![int(0, kind), field(1, rows)],
        }])
    }

    #[test]
    fn reads_the_last_row_of_a_table() {
        // Two garden rows whose second section opens with the model, a string f0.
        let row = |plant: &'static str, period: i64, single: i64| {
            vec![
                vec![string(0, plant)],
                vec![string(0, "plant_sprout"), string(5, "nothing")],
                vec![
                    int(0, period),
                    int(1, 2),
                    real(2, 7.0),
                    objects_of(3, vec![object(vec![string(0, "harvest_x"), real(1, 1.0)])]),
                    int(6, single),
                    int(10, 1),
                ],
            ]
        };
        let data = table_of(64, vec![row("plant/a", 3, 0), row("Plant/B", 6, 1)]);
        assert!(!binfab::parse_sections(&data).is_complete());
        assert_eq!(binfab::encode_document(&binfab::parse_table(&data)), data);
        let rows = table(GARDENING_PATH, &data, GardenPlant::read).expect("rows");
        let last = &rows[1];
        assert_eq!(
            (last.plant.as_str(), last.period),
            ("plant/b", Some(Period::ThreeDay))
        );
        assert_eq!((last.waterings, last.again, last.lifetime), (2, 1, 7.0));
        assert_eq!(last.harvest, [("harvest_x".to_owned(), 1.0)]);
        assert!(last.single && !rows[0].single);
        assert!(table(PLANTS_PATH, &data[..data.len() - 2], ResourcePlant::read).is_err());
    }

    #[test]
    fn a_plant_items_body_keeps_both_sections() {
        // A kind-64 plant item: the material {0: 64, 1: 0, 2: body s0, body s1, 3: 0}, then the
        // section's own f3 and f4 (module docs).
        let interactive = object(vec![
            string(0, "plant/meta/garden_upkeep_interactive"),
            field(1, Value::Fixed64(u64::MAX)),
            string(2, ""),
        ]);
        let mut component = vec![0x1E, 0x2E];
        for material in [int(0, 64), int(1, 0), field(2, interactive)] {
            binfab::encode_field(&material, &mut component);
        }
        let shared = vec![field(0, Value::Fixed64(0)), int(1, 1), string(3, "")];
        component.extend(body(vec![
            shared,
            vec![int(3, 0)],
            vec![int(3, 1), int(4, 0)],
        ]));
        let mut plants = Plants::default();
        let item = prefab(vec![(PLACEMENT_COMPONENT, component)]);
        plants.read_prefab("prefabs/plant/vegetable_plant_cabbage.binfab", &item);
        let item = plants.item("plant/vegetable_plant_cabbage").expect("item");
        assert_eq!((item.kind, item.value), (64, 0));
        let cell = binfab::parse_sections(&item.body);
        assert!(cell.is_complete(), "{cell}");
        assert_eq!(cell.sections.len(), 2);
        let interactive = cell.sections[0].str(0);
        assert_eq!(interactive, Some("plant/meta/garden_upkeep_interactive"));
        assert_eq!(whole(&cell.sections[1], 1), Some(1));
    }

    #[test]
    fn periods_start_as_the_exe_counts_them() {
        const HOUR: i64 = 3_600_000;
        // 2026-11-08 (Unix day 20,765, odd, ≡ 2 mod 3) at 16:00 UTC, a Sunday.
        let day = 20_765 * DAY;
        let at = day + 16 * HOUR;
        assert_eq!(Period::Daily.start(at), day + DAY_START);
        assert_eq!(Period::Daily.start(day + 10 * HOUR), day - DAY + DAY_START);
        assert_eq!(Period::Hourly.start(at + 59_999), at);
        assert_eq!(Period::Minute.start(at + 61_000), at + 60_000);
        // A TwoDay period starts on an even day, a ThreeDay one on a day ≡ 1 mod 3.
        assert_eq!(Period::TwoDay.start(at), day - DAY + DAY_START);
        assert_eq!(Period::ThreeDay.start(at), day - DAY + DAY_START);
        assert_eq!(
            Period::ThreeDay.start(day - DAY + 10 * HOUR),
            day - 4 * DAY + DAY_START
        );
        // The Monday before, 2026-11-02.
        assert_eq!(Period::Weekly.start(at), day - 6 * DAY + DAY_START);
        assert_eq!(Period::Once.start(at), 0);
        assert_eq!(Period::of(6).map(Period::length), Some(3 * DAY));
        assert_eq!(Period::of(-1), None);
    }
}

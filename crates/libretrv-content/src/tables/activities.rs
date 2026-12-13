//! The activities, `prefabs/meta/activities/*.binfab`: the adventures (daily objectives) the
//! Adventures window lists, the expertise threads and the tiny quests; the limits of
//! `prefabs/meta/activity.binfab`; and the adventure givers, the NPC prefabs that hold an
//! `AdventureSourceComponent` (0x336).
//!
//! A file's root holds `{1: the activities, 2: the category}` (FACT, 103-457; the category zigzag,
//! as the player's 0x23A f6 states show it, OBSERVED 5 for an agent adventure and 8 for an auto
//! adventure). An activity's fields, read with [`binfab::parse_table`]:
//!
//! | Field | Reading |
//! |---|---|
//! | 0, 1, 2 | its id, name key and long description key (FACT) |
//! | 3 | the objective: a polymorphic object, its type's name and then its own fields (FACT) |
//! | 4 | the claim paid at completion, a key of `prefabs/claim` (FACT) |
//! | 11 | float: 300 on every club adventure, 5 agent, 10 Geodian (INFERRED experience) |
//! | 12 | float seconds the adventure runs: 64,800 on the dailies, -1 none (FACT; OBSERVED the state's f8 is its start plus this) |
//! | 14 | bool: true on the agent adventures (UNKNOWN) |
//! | 15 | the descriptor key the giver's dialog shows (FACT) |
//!
//! The objective is written as every polymorphic value of the files is: its type's name, its base
//! section (empty in these files), then its own section, the requirements inside it polymorphic
//! again. The tree reader closes an object at its first END, so a nested polymorphic value's own
//! section pushes the objective's later fields, and the activity's sections, one level out
//! (module docs of [`binfab`]); [`Objective`] gathers them back and keeps the own fields as the
//! client's state copies them ([`Objective::own`]). The fields read per type, FACT shape, INFERRED
//! names:
//!
//! | Type | Targets | Count | Tags | Zones (a `zonetag` requirement) |
//! |---|---|---|---|---|
//! | `itemacquired` | 0 | 1 | 6 | 5 |
//! | `npckilled` | 0 | 1 | 3 | 5 |
//! | `itemLooted` | 0 | 1 | 3 | — |
//! | `itemfished` | 0 | 1 | 3 | 4 |
//! | `quest` | 0 (quest names) | 2 | — | 1 |
//! | `interacted` | 0 | 3 | — | 2 |
//! | `craftingComplete` | 0 (stations) | 3 | — | — |
//! | `metric` | — (f0 the `KPlayerMetric`) | 1 | — | — |
//! | `requestWorld` | — (f0 the world kind's name, f1 zigzag the least zone level, −1 any) | — | — | — |
//! | `adventurecompleted` | 0 (objective ids; f3 the categories) | 1 | — | — |
//! | `objectivesetany` | — (f0 a string map of objectives) | — | — | — |
//! | `activeUI` | — (f0 the window's name) | — | — | — |
//! | `craftingComplete` | 0 (stations; f1 the recipes) | 3 | — | — |
//! | `itemconsumed` | 0 | 1 | 3 | — |
//! | `blockplaced` | 0 | 2 (`Build` 25, `Place Blocks` 25) | 1 | — |
//! | `professionRank` | 1 (professions; f0 the rank, its count) | 0 | — | — |
//! | `statTotal` | — (f1 the stats, zigzag; f0 the total to reach, its count) | 0 | — | — |
//! | `equipped` | — (f0 the slot types, f1 the `KCollectionType`s chosen, zigzag) | — | — | — |
//! | `starterclass`, `cornerstoneClaimed`, `mounttype`, `mount`, `equipGem`, `challengeCompleted` | — | — | — | — |
//! | `trigger` | 0 (the keys an `ObjectiveTrigger` effect, 0x392, names) | 2 | — | 3 |
//! | `jump`, `walk`, `classlevel`, `mastery` | — (`classlevel`'s f1 the class, −1 any) | 0 (jumps, blocks, the level) | — | — |
//! | `upgradematerial` | 0 (materials) | 1 | — | — |
//! | `itemupgrade` | — (f0 the `KItemUpgradeType`s, zigzag) | 1 | — | — |
//! | `tomelevel` | — | 1 | — | — |
//! | `collectionUnlock` | 1 (items; f0 the `KCollectionType`s) | 4 | — | — |
//! | `subclassequipped` | — | 2 | — | — |
//! | `objectivesetall` | — (f0 a string map of objectives, every one met) | — | — | — |
//!
//! A `requestWorld`'s f2 names a place within the world kind when not empty (`shadowtower_lobby`,
//! a portal's key); a `quest`'s f1 may be a `zonelevel` requirement, its own f0 the least zone level
//! (FACT, the install: `expertise_gems_36`'s 10).
//!
//! `prefabs/meta/activity.binfab` (FACT): f1 the golden thread's hub step, f3 the active limits
//! `[{0: max, 1: category}]`, f4 the threads by name `{1: [objective ids]}`, f5 the daily reward
//! caps `[{0: cap, 1: category}]`.
//!
//! `prefabs/meta/goldenthread/goldenthread.binfab` (FACT, [`GOLDEN_THREAD_PATH`]) holds the
//! personal objectives the threads name, the golden thread's 47 among them, in the activity files'
//! layout under root f0 and with no category: the official 0x23A states give them category 1,
//! Quests (OBSERVED, the new-account capture's entries). Field 11 is 1 on the golden thread's
//! steps from `golden_thread_00_interact` on and 0 on the tutorial's (FACT), and only those paid
//! experience (OBSERVED).
//!
//! `prefabs/club/adventure_npcs.binfab` (FACT, [`HERO_TABLE_PATH`]) weighs the club heroes a Rally
//! of Heroes summons: root f0 a string map from each hero's prefab to `{0: [{0: fixture prefab,
//! 1: [weight at tier 1, 2, 3]}]}`, the Repose of Heroes' and the Rally's ([`Activities::heroes`]).

use std::collections::BTreeMap;

use serde::Serialize;

use super::catalog::{float, int, strings, text};
use crate::binfab::{self, Field, Object, Value};
use crate::{Error, Install};

/// The folder of the activity files.
pub const ACTIVITIES_DIR: &str = "prefabs/meta/activities";

/// The limits and threads.
pub const ACTIVITY_META_PATH: &str = "prefabs/meta/activity.binfab";

/// The personal objectives the threads name (module docs).
pub const GOLDEN_THREAD_PATH: &str = "prefabs/meta/goldenthread/goldenthread.binfab";

/// The NPC prefabs scanned for adventure givers.
pub const NPC_PREFABS: &str = "prefabs/npc/**";

/// The club heroes' weights (module docs).
pub const HERO_TABLE_PATH: &str = "prefabs/club/adventure_npcs.binfab";

/// The adventure source component (FACT, registry 411, `AdventureSourceComponent`).
pub const ADVENTURE_SOURCE_COMPONENT: u64 = 0x336;

/// The categories (FACT, `FUN_1402dd4a0` names them; 8 and 11 have no title).
pub mod category {
    /// Events.
    pub const EVENTS: i64 = 0;
    /// Quests, the expertise threads.
    pub const QUESTS: i64 = 1;
    /// Club adventures for a member of the giver's club.
    pub const CLUB: i64 = 2;
    /// Club adventures for anyone else.
    pub const CLUB_GUEST: i64 = 3;
    /// Tutorial.
    pub const TUTORIAL: i64 = 4;
    /// The Trove Agency (`$ActivityNPCAdventures`).
    pub const AGENCY: i64 = 5;
    /// The Geodian Guild.
    pub const GEODIAN: i64 = 6;
    /// Crystallogy.
    pub const CRYSTALLOGY: i64 = 7;
    /// The 24-hour auto adventures and the event dailies.
    pub const AUTO: i64 = 8;
    /// The tiny quests.
    pub const TINY: i64 = 11;
    /// How many the player's 0x23A f11 counts (OBSERVED 12 counters).
    pub const COUNT: usize = 12;
}

/// An objective (module docs).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Objective {
    /// Its type's name as written (`itemacquired`, `quest`, `ObjectiveSetAny`, ...).
    pub kind: String,
    /// Its own fields, each as its token and value are written (the definition's bytes), in file
    /// order: what the state of an accepted objective copies (OBSERVED, the c1 and hub goldens).
    pub own: Vec<(u64, Vec<u8>)>,
    /// What it names: prefabs, quest names, stations or an `upgradepath`'s upgrade nodes (its
    /// f1, FACT `battery_02` in the Geodian thread's step 16).
    pub targets: Vec<String>,
    /// How many it takes; 1 when the file names none.
    pub count: i64,
    /// The tags a target may carry instead of being named.
    pub tags: Vec<String>,
    /// The zone tags of its `zonetag` requirement; empty for anywhere.
    pub zones: Vec<String>,
    /// A `metric`'s `KPlayerMetric`.
    pub metric: Option<i64>,
    /// A `requestWorld`'s world name.
    pub world: Option<String>,
    /// A `requestWorld`'s least zone level; −1 for any.
    pub zone: Option<i64>,
    /// A `requestWorld`'s place within the world kind (its f2), when it names one.
    pub place: Option<String>,
    /// A `quest`'s least zone level, its `zonelevel` requirement's.
    pub least_zone: Option<i64>,
    /// An `itemUpgrade`'s `KItemUpgradeType`s.
    pub upgrades: Vec<i64>,
    /// An `activeUI`'s window.
    pub ui: Option<String>,
    /// A `craftingComplete`'s recipes.
    pub recipes: Vec<String>,
    /// An `equipped`'s slot types ([`super::slot_type`]).
    pub slots: Vec<i64>,
    /// An `equipped`'s collection types chosen (`KCollectionType`: 0 a style), a
    /// `collectionUnlock`'s types unlocked.
    pub collections: Vec<i64>,
    /// An `adventurecompleted`'s categories.
    pub categories: Vec<i64>,
    /// An `objectivesetany`'s or `objectivesetall`'s objectives, by name.
    pub any: Vec<(String, Objective)>,
    /// A `statTotal`'s stats, the client's stat types (`golden_thread_hidden_power_rank` names 25,
    /// the power rank).
    pub stats: Vec<i64>,
}

impl Objective {
    /// Its type, ASCII case folded.
    #[must_use]
    pub fn kind_folded(&self) -> String {
        self.kind.to_ascii_lowercase()
    }

    /// The objective of a polymorphic value's fields: its type, its base, then its own fields
    /// (module docs).
    fn read(fields: &[&Field<'_>]) -> Self {
        let kind = fields.first().and_then(|f| f.value.as_str());
        let own: Vec<&Field<'_>> = fields.iter().skip(2).copied().collect();
        let mut objective = Self {
            kind: kind.unwrap_or_default().to_owned(),
            count: 1,
            ..Self::default()
        };
        let mut section = Object::default();
        for field in &own {
            let normal = Field {
                number: field.number,
                value: normalized(&field.value),
            };
            let mut bytes = Vec::new();
            binfab::encode_field(&normal, &mut bytes);
            objective.own.push((field.number, bytes));
            section.fields.push(normal);
        }
        let (targets, count, tags, zones) = match objective.kind_folded().as_str() {
            "itemacquired" => (Some(0), Some(1), Some(6), Some(5)),
            "npckilled" => (Some(0), Some(1), Some(3), Some(5)),
            "itemlooted" => (Some(0), Some(1), Some(3), None),
            "itemfished" => (Some(0), Some(1), Some(3), Some(4)),
            "quest" => (Some(0), Some(2), None, Some(1)),
            "interacted" => (Some(0), Some(3), None, Some(2)),
            "craftingcomplete" => (Some(0), Some(3), None, None),
            "blockplaced" => (Some(0), Some(2), Some(1), None),
            "itemconsumed" => (Some(0), Some(1), Some(3), None),
            "adventurecompleted" => (Some(0), Some(1), None, None),
            "professionrank" => (Some(1), Some(0), None, None),
            "stattotal" => (None, Some(0), None, None),
            "metric" => (None, Some(1), None, None),
            "trigger" => (Some(0), Some(2), None, Some(3)),
            "jump" | "walk" | "classlevel" | "mastery" => (None, Some(0), None, None),
            "upgradematerial" => (Some(0), Some(1), None, None),
            "itemupgrade" | "tomelevel" => (None, Some(1), None, None),
            "collectionunlock" => (Some(1), Some(4), None, None),
            "subclassequipped" => (None, Some(2), None, None),
            "upgradepath" => (Some(1), None, None, None),
            _ => (None, None, None, None),
        };
        if let Some(at) = targets {
            objective.targets = strings(&section, at);
        }
        if let Some(count) = count.and_then(|at| int(&section, at)) {
            objective.count = count;
        }
        if let Some(at) = tags {
            objective.tags = strings(&section, at);
        }
        let zones = zones.and_then(|at| section.get(at)).and_then(zone_tags);
        objective.zones = zones.unwrap_or_default();
        let ints = |at| {
            let items = section.items(at).unwrap_or_default();
            items
                .iter()
                .filter_map(Value::as_zigzag)
                .collect::<Vec<_>>()
        };
        match objective.kind_folded().as_str() {
            "metric" => objective.metric = int(&section, 0),
            "requestworld" => {
                objective.world = section.str(0).map(str::to_owned);
                objective.zone = int(&section, 1);
                let place = section.str(2).filter(|place| !place.is_empty());
                objective.place = place.map(str::to_owned);
            }
            "quest" => {
                let least = section
                    .get(1)
                    .and_then(|value| requirement(value, "zonelevel"));
                objective.least_zone = least.and_then(|own| int(own, 0));
            }
            "itemupgrade" => objective.upgrades = ints(0),
            "collectionunlock" => objective.collections = ints(0),
            "activeui" => objective.ui = section.str(0).map(str::to_owned),
            "craftingcomplete" => objective.recipes = strings(&section, 1),
            "equipped" => (objective.slots, objective.collections) = (ints(0), ints(1)),
            "stattotal" => objective.stats = ints(1),
            "adventurecompleted" => {
                let items = section.items(3).unwrap_or_default();
                objective.categories = items.iter().filter_map(Value::as_zigzag).collect();
            }
            "objectivesetany" | "objectivesetall" => {
                if let Some(Value::StringMap { entries, .. }) = section.get(0) {
                    objective.any = entries
                        .iter()
                        .filter_map(|(name, value)| {
                            let name = std::str::from_utf8(name).ok()?.to_owned();
                            Some((name, Self::read(&part_fields(value))))
                        })
                        .collect();
                }
            }
            _ => {}
        }
        objective
    }
}

/// The fields of a polymorphic value the tree reader gave: an object's, or every section's.
fn poly_fields<'v, 'a>(value: &'v Value<'a>) -> Vec<&'v Field<'a>> {
    match value {
        Value::Object(object) => object.fields.iter().collect(),
        Value::Sections(sections) => sections.iter().flat_map(|s| &s.fields).collect(),
        _ => Vec::new(),
    }
}

/// The fields of a set's objective as [`normalized`] wrote it back, `{0: type, 1: [base, own]}`:
/// its type, its base and then its own section's fields, as [`Objective::read`] takes them.
fn part_fields<'v, 'a>(value: &'v Value<'a>) -> Vec<&'v Field<'a>> {
    let Value::Object(object) = value else {
        return poly_fields(value);
    };
    match object.fields.get(1).map(|field| &field.value) {
        Some(Value::Sections(sections)) => (object.fields.iter().take(2))
            .chain(sections.iter().skip(1).flat_map(|section| &section.fields))
            .collect(),
        _ => object.fields.iter().collect(),
    }
}

/// A requirement written back ([`normalized`]) of the type `kind`: its own section; none for
/// `null`, another type or one with no own fields.
fn requirement<'v, 'a>(value: &'v Value<'a>, kind: &str) -> Option<&'v Object<'a>> {
    let poly = value.as_object()?;
    if !poly.str(0)?.eq_ignore_ascii_case(kind) {
        return None;
    }
    poly.get(1)?.as_sections()?.get(1)
}

/// A requirement's zone tags, written back ([`normalized`]): a `zonetag`'s own f0; none for `null`
/// or another type.
fn zone_tags(value: &Value<'_>) -> Option<Vec<String>> {
    let own = requirement(value, "zonetag")?;
    let items = own.items(0)?;
    Some(
        items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
    )
}

/// `value` as written: a polymorphic object the tree reader gave as one object `{0: type, 1:
/// base, own fields...}` is written back as its type, then its base and own sections, then its END
/// (module docs); everything else as it is, its elements and fields likewise.
fn normalized<'a>(value: &Value<'a>) -> Value<'a> {
    match value {
        Value::Object(object) => {
            let poly = matches!(
                (object.fields.first(), object.fields.get(1)),
                (Some(kind), Some(base))
                    if kind.number == 0
                        && kind.value.as_str().is_some()
                        && base.number == 1
                        && matches!(base.value, Value::Object(_))
            );
            if !poly {
                return Value::Object(normalized_object(object));
            }
            let Value::Object(base) = &object.fields[1].value else {
                return value.clone();
            };
            let mut sections = vec![normalized_object(base)];
            if object.fields.len() > 2 {
                sections.push(normalized_object(&Object {
                    fields: object.fields[2..].to_vec(),
                }));
            }
            let held = match sections.len() {
                1 => Value::Object(sections.remove(0)),
                _ => Value::Sections(sections),
            };
            Value::Object(Object {
                fields: vec![
                    object.fields[0].clone(),
                    Field {
                        number: 1,
                        value: held,
                    },
                ],
            })
        }
        Value::Sections(sections) => {
            let fields: Vec<Field<'a>> = sections
                .iter()
                .flat_map(|section| section.fields.iter().cloned())
                .collect();
            normalized(&Value::Object(Object { fields }))
        }
        Value::Vector {
            items,
            element,
            header_extra,
        } => Value::Vector {
            items: items.iter().map(normalized).collect(),
            element: *element,
            header_extra: *header_extra,
        },
        Value::StringMap {
            entries,
            element,
            header_extra,
        } => Value::StringMap {
            entries: entries.iter().map(|(k, v)| (*k, normalized(v))).collect(),
            element: *element,
            header_extra: *header_extra,
        },
        other => other.clone(),
    }
}

fn normalized_object<'a>(object: &Object<'a>) -> Object<'a> {
    Object {
        fields: object
            .fields
            .iter()
            .map(|field| Field {
                number: field.number,
                value: normalized(&field.value),
            })
            .collect(),
    }
}

/// One activity (module docs).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Activity {
    /// Its id.
    pub id: String,
    /// Its name key.
    pub name: String,
    /// Its long description key.
    pub description: String,
    /// Its category ([`category`]), its file's.
    pub category: i64,
    /// The stem of its file.
    pub file: String,
    /// What it asks.
    pub objective: Objective,
    /// The claim it pays.
    pub claim: String,
    /// Field 11 (INFERRED experience).
    pub experience: f32,
    /// Field 12: the seconds it runs; 0 or less for no end.
    pub duration: f32,
    /// Field 14.
    pub agent: bool,
    /// Field 15: its descriptor key.
    pub descriptor: String,
}

impl Activity {
    /// Whether the client counts it available again after its completion, so that a
    /// `personalobjective` with field 3 set asks for a completion within its period (FACT 475
    /// `0x1407569a0`: a value of 2, 3, 4, 6, 7 or 8 at +0x2E8 of the object its definition refers
    /// to, or 5 with field 12 at 0 or more; INFERRED that value is the category, whose numbers
    /// these are). A golden-thread or expertise step never is.
    #[must_use]
    pub fn repeats(&self) -> bool {
        match self.category {
            category::AGENCY => self.duration >= 0.0,
            category::CLUB..=category::TUTORIAL
            | category::GEODIAN
            | category::CRYSTALLOGY
            | category::AUTO => true,
            _ => false,
        }
    }

    /// The activity of a vector element of a file of `category` (module docs).
    fn read(value: &Value<'_>, category: i64, file: &str) -> Option<Self> {
        let sections: Vec<&Object<'_>> = match value {
            Value::Object(object) => vec![object],
            Value::Sections(sections) => sections.iter().collect(),
            _ => return None,
        };
        let first = sections.first()?;
        let at = first.fields.iter().position(|field| field.number == 3)?;
        // The fields after the objective's: the last section's, when the reader made several. One
        // section holds an objective whose own section closed in place (its fields inside it, as
        // a `starterclass`'s none), so every field after it is the activity's.
        let single = sections.len() == 1;
        let tail = *sections.last()?;
        let mut objective: Vec<&Field<'_>> = poly_fields(&first.fields[at].value);
        if !single {
            objective.extend(&first.fields[at + 1..]);
        }
        if sections.len() > 2 {
            objective.extend(
                sections[1..sections.len() - 1]
                    .iter()
                    .flat_map(|s| &s.fields),
            );
        }
        Some(Self {
            id: text(first, 0),
            name: text(first, 1),
            description: text(first, 2),
            category,
            file: file.to_owned(),
            objective: Objective::read(&objective),
            claim: text(tail, 4),
            experience: float(tail, 11).unwrap_or_default(),
            duration: float(tail, 12).unwrap_or(-1.0),
            agent: int(tail, 14) == Some(1),
            descriptor: text(tail, 15),
        })
    }
}

/// An adventure giver's 0x336 (FACT, `AdventureSourceComponent`, its second section).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct AdventureSource {
    /// s1.0: the adventure on offer now; empty in the prefabs, where the server picks it.
    pub offered: String,
    /// s1.1: the pool, each adventure with its weight (the entry's f2).
    pub pool: Vec<(String, f32)>,
    /// s1.2: the seconds an offer stands (INFERRED the rotation; 54,000 on the prefabs read), a
    /// club hero's stay (FACT: 86,400 to 3,600 s from common to legendary, the client's "leaves in").
    pub rotation: f64,
    /// s1.6: 200 on every club hero (INFERRED the Clubits its banish costs); 0 when absent.
    pub cost: i64,
}

impl AdventureSource {
    /// The source of a 0x336 body's sections.
    #[must_use]
    pub fn read(sections: &[Object<'_>]) -> Self {
        let Some(own) = sections.get(1) else {
            return Self::default();
        };
        let pool = own.items(1).unwrap_or_default().iter();
        let pool = pool.filter_map(|entry| {
            let entry = entry.as_object().or_else(|| entry.as_sections()?.first())?;
            Some((text(entry, 0), float(entry, 2).unwrap_or(1.0)))
        });
        Self {
            offered: text(own, 0),
            pool: pool.collect(),
            rotation: own.get(2).and_then(Value::as_f64).unwrap_or(86_400.0),
            cost: int(own, 6).unwrap_or_default(),
        }
    }

    /// The adventure this giver puts on offer: its own s1.0 when it holds one, else one of its pool
    /// drawn by weight with the uniform `draw` (any `u64`), any of it alike when no entry weighs
    /// anything (the club heroes': their weights are by fixture, every one 0.05 at the Rally's tier
    /// 1, FACT); `None` for an empty pool. The client
    /// offers an adventure only from a giver whose s1.0 names one (FACT `FUN_1405f5da0`), and the
    /// prefabs leave it empty for the server to fill (FACT, the install; OBSERVED, c1's outpost
    /// giver born with its one pool entry there).
    #[must_use]
    pub fn drawn(&self, draw: u64) -> Option<&str> {
        if !self.offered.is_empty() {
            return Some(&self.offered);
        }
        let weighed: f64 = (self.pool.iter()).map(|(_, w)| f64::from(w.max(0.0))).sum();
        let weight = |&(_, weight): &&(String, f32)| {
            if weighed > 0.0 {
                f64::from(weight.max(0.0))
            } else {
                1.0
            }
        };
        let total: f64 = self.pool.iter().map(|entry| weight(&entry)).sum();
        // The top 53 bits as a fraction of one, as many as an f64 holds exactly.
        let mut left = (draw >> 11) as f64 / (1_u64 << 53) as f64 * total;
        let picked = self.pool.iter().find(|entry| {
            left -= weight(entry);
            left < 0.0
        });
        picked.or(self.pool.first()).map(|(id, _)| id.as_str())
    }

    /// Whether `id` is on offer: the offer when there is one, else any of the pool.
    #[must_use]
    pub fn offers(&self, id: &str) -> bool {
        if self.offered.is_empty() {
            self.pool.iter().any(|(of, _)| of.eq_ignore_ascii_case(id))
        } else {
            self.offered.eq_ignore_ascii_case(id)
        }
    }
}

/// Every activity of the install, the limits and the adventure givers.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Activities {
    /// The activities by id, ASCII case folded.
    pub by_id: BTreeMap<String, Activity>,
    /// The most a player holds at once, by category; a category not listed has no limit.
    pub active_limits: BTreeMap<i64, i64>,
    /// The completions a day that pay, by category.
    pub daily_caps: BTreeMap<i64, i64>,
    /// The threads, by name: their objectives in order.
    pub threads: BTreeMap<String, Vec<String>>,
    /// The adventure givers by prefab path (`npc/pebble_gabbro_aide`), ASCII case folded.
    pub sources: BTreeMap<String, AdventureSource>,
    /// The club heroes' weights by prefab path (`npc/fixtures/adventure_boot_muddy`, ASCII case
    /// folded): each fixture's weight at its tiers 1 to 3 ([`HERO_TABLE_PATH`]).
    pub heroes: BTreeMap<String, Vec<(String, Vec<f32>)>>,
}

impl Activities {
    /// Reads every file of [`ACTIVITIES_DIR`], [`ACTIVITY_META_PATH`] and the givers of
    /// [`NPC_PREFABS`]; empty parts where the install lacks them.
    ///
    /// # Errors
    ///
    /// [`Error`] when a file cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        let mut activities = Self::default();
        for entry in install.entries_in_dir(ACTIVITIES_DIR) {
            let stem = entry.name().trim_end_matches(".binfab").to_owned();
            activities.add_file(&install.read_entry(entry)?, &stem);
        }
        if install.entry(ACTIVITY_META_PATH).is_some() {
            activities.add_meta(&install.read(ACTIVITY_META_PATH)?);
        }
        if install.entry(GOLDEN_THREAD_PATH).is_some() {
            activities.add_personal(&install.read(GOLDEN_THREAD_PATH)?);
        }
        if install.entry(HERO_TABLE_PATH).is_some() {
            activities.add_heroes(&install.read(HERO_TABLE_PATH)?);
        }
        for entry in install.entries(NPC_PREFABS)? {
            let data = install.read_entry(entry)?;
            if let Some(source) = source_of(&data) {
                let path = entry.path().trim_start_matches("prefabs/");
                let path = path.trim_end_matches(".binfab").to_ascii_lowercase();
                activities.sources.insert(path, source);
            }
        }
        Ok(activities)
    }

    /// Adds the activities of one file, `stem` its name (module docs).
    pub fn add_file(&mut self, data: &[u8], stem: &str) {
        let doc = binfab::parse_table(data);
        let Some(root) = doc.root() else {
            return;
        };
        let category = int(root, 2).unwrap_or_default();
        for value in root.items(1).unwrap_or_default() {
            if let Some(activity) = Activity::read(value, category, stem) {
                self.by_id
                    .insert(activity.id.to_ascii_lowercase(), activity);
            }
        }
    }

    /// Adds the personal objectives of [`GOLDEN_THREAD_PATH`] (module docs), as category 1; an id
    /// an activity file holds keeps that file's.
    pub fn add_personal(&mut self, data: &[u8]) {
        let doc = binfab::parse_table(data);
        let Some(root) = doc.root() else {
            return;
        };
        let stem = "goldenthread";
        for value in root.items(0).unwrap_or_default() {
            if let Some(activity) = Activity::read(value, category::QUESTS, stem) {
                let id = activity.id.to_ascii_lowercase();
                self.by_id.entry(id).or_insert(activity);
            }
        }
    }

    /// The thread `id` is a step of, and its place there; the first thread that lists it, ASCII
    /// case ignored.
    #[must_use]
    pub fn thread_of(&self, id: &str) -> Option<(&str, usize)> {
        self.threads.iter().find_map(|(name, steps)| {
            let at = steps
                .iter()
                .position(|step| step.eq_ignore_ascii_case(id))?;
            Some((name.as_str(), at))
        })
    }

    /// Adds the club heroes' weights of [`HERO_TABLE_PATH`] (module docs).
    pub fn add_heroes(&mut self, data: &[u8]) {
        let doc = binfab::parse_sections(data);
        let Some(Value::StringMap { entries, .. }) = doc.root().and_then(|root| root.get(0)) else {
            return;
        };
        for (prefab, value) in entries {
            let Some(hero) = value.as_object() else {
                continue;
            };
            let fixtures = hero.items(0).unwrap_or_default().iter();
            let fixtures = fixtures.filter_map(|fixture| {
                let fixture = fixture.as_object()?;
                let weights = fixture.items(1).unwrap_or_default().iter();
                Some((
                    text(fixture, 0),
                    weights.filter_map(Value::as_f32).collect(),
                ))
            });
            let prefab = String::from_utf8_lossy(prefab).to_ascii_lowercase();
            self.heroes.insert(prefab, fixtures.collect());
        }
    }

    /// Adds the limits and threads of [`ACTIVITY_META_PATH`] (module docs).
    pub fn add_meta(&mut self, data: &[u8]) {
        let doc = binfab::parse_sections(data);
        let Some(root) = doc.root() else {
            return;
        };
        let pairs = |at| {
            let items = root.items(at).unwrap_or_default().iter();
            items
                .filter_map(|item| {
                    let item = item.as_object()?;
                    Some((int(item, 1)?, int(item, 0)?))
                })
                .collect::<BTreeMap<i64, i64>>()
        };
        self.active_limits = pairs(3);
        self.daily_caps = pairs(5);
        if let Some(Value::StringMap { entries, .. }) = root.get(4) {
            for (name, value) in entries {
                let Some(thread) = value.as_object() else {
                    continue;
                };
                let name = String::from_utf8_lossy(name).into_owned();
                self.threads.insert(name, strings(thread, 1));
            }
        }
    }

    /// The activity of `id`, ASCII case ignored.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Activity> {
        self.by_id.get(&id.to_ascii_lowercase())
    }

    /// The giver of the prefab `path` (`npc/pebble_gabbro_aide`, `prefabs/` and `.binfab` left
    /// out), ASCII case ignored.
    #[must_use]
    pub fn source(&self, path: &str) -> Option<&AdventureSource> {
        let path = path
            .trim_start_matches("prefabs/")
            .trim_end_matches(".binfab");
        self.sources.get(&path.to_ascii_lowercase())
    }
}

/// The adventure source of an NPC prefab's bytes, when it has one.
#[must_use]
pub fn source_of(data: &[u8]) -> Option<AdventureSource> {
    let binfab::Binfab::Entity { components, .. } = binfab::parse(data) else {
        return None;
    };
    let component = components
        .iter()
        .find(|component| component.kind == ADVENTURE_SOURCE_COMPONENT)?;
    Some(AdventureSource::read(&component.parse().sections))
}

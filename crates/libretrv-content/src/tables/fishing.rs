//! Fishing's tables (FACT, the 103-457 install). The catch itself is the server's: the client
//! holds no catch table (FACT, 0x202's catch slots are empty in it), so `libretrv_world::fishing`
//! draws one from these lists and the overlay of data/fishing.yaml.
//!
//! - The poles, `collections/fishing/*_pole`: the liquids they fish (0xD4 base tags), and 0x200
//!   section 1's projectile, cost, speed and gravity, and the model (0x4A field 0). The chain the
//!   projectile starts is followed through each prefab's spawner 0x146 field 0 to the bobber, the
//!   prefab holding 0x206, whose fields 8 to 11 are kept.
//! - `meta/fishing/fishingspeeddata` (bite range by speed key), `fishingraritydata` (common,
//!   uncommon and rare shares by rarity key), `fishtrophydata` (no trophy, basic, silver and gold
//!   shares by trophy key) and `fishweightdata` (field 0 the size classes' shares, field 1 each
//!   fish size's band in pounds): `{0: key, ...}` rows in root field 0, read by key.
//! - `fish/fish`: each fish's size, field 4 of its row, and its wall trophies, fields 1 to 3: the
//!   one a Loot Collector adds for a trophy of size class 1 (basic), 2 (silver) or 3 (gold) (FACT
//!   `FUN_1407db2d0`, [`Fish::trophy`]).
//! - The fish, `item/fish/**`: rarity (0x62 field 9) and tags (0xD4).
//! - The candidates by liquid: `abilities/daily/daily_fish_<liquid>_<pools|nonpools>_spawner`,
//!   whose 0x7FA section 2 field 6 lists every fish the daily counts for that liquid, open or pool
//!   (FACT the dump: field 5 is 1 for open and 2 for pool fishing, `KFishingType`).
//! - The baits, `effects/fishingbait/*`: 0x7F2 section 0 field 4 the seconds, section 1 field 0
//!   the uses and section 2 fields 0 to 2 the rarity, trophy and speed keys. Section 2's fields 3
//!   to 6 name bonus tags no file defines and are not read.
//! - The pools, `placeable/fishingpools/**`: the body of their 0x64 material (kind 179), field 0
//!   the catches before it empties, 6 the server's table key, 7 its liquid kind and 8 its rarity
//!   key. The body is kept whole too: a placed pool's cell carries it to the client, as a seed's
//!   does ([`super::plants`]; INFERRED, the official pool cells carry a body, `libretrv_world`'s
//!   decorations module docs).

use std::collections::BTreeMap;

use serde::Serialize;

use super::catalog::{float, int, item_def, objects, strings, text};
use super::effects::{SPAWNER_COMPONENT, TAGS_COMPONENT, double, prefab_key, whole, wholes};
use super::items::PLACEMENT_COMPONENT;
use crate::binfab::{self, Object, Value};
use crate::{Error, Install};

/// Where the poles and their bobber chains live.
pub const POLES_DIR: &str = "prefabs/collections/fishing/";
/// The bite ranges by speed key.
pub const SPEED_PATH: &str = "prefabs/meta/fishing/fishingspeeddata.binfab";
/// The rarity shares by rarity key.
pub const RARITY_PATH: &str = "prefabs/meta/fishing/fishingraritydata.binfab";
/// The trophy shares by trophy key.
pub const TROPHY_PATH: &str = "prefabs/meta/fishing/fishtrophydata.binfab";
/// The weight bands by fish size.
pub const WEIGHT_PATH: &str = "prefabs/meta/fishing/fishweightdata.binfab";
/// Each fish's size.
pub const FISH_SIZES_PATH: &str = "prefabs/fish/fish.binfab";
/// Where the fish items live.
pub const FISH_DIR: &str = "prefabs/item/fish/";
/// The daily procs whose lists name each liquid's fish.
pub const CANDIDATES: &str = "prefabs/abilities/daily/daily_fish_*_spawner.binfab";
/// Where the bait effects live.
pub const BAITS_DIR: &str = "prefabs/effects/fishingbait/";
/// Where the fishing pools live.
pub const POOLS_DIR: &str = "prefabs/placeable/fishingpools/";

/// The pole's item component, `FishingPole` (index 256; FACT).
pub const POLE_COMPONENT: u64 = 0x200;
/// The marker on a pole's `*_bobber_explosion` whose birth is the authority's lure check (index
/// 258; FACT `FUN_1406d7790`).
pub const LURE_CHECK_COMPONENT: u64 = 0x204;
/// The bobber, `FishingLure` (index 259).
pub const BOBBER_COMPONENT: u64 = 0x206;
/// A bait effect's component (index 1017; FACT, the 24 baits).
pub const BAIT_COMPONENT: u64 = 0x7F2;
/// A fish item's catch data, `{0: weight in hundredths of a pound, 1: size class, 2: version}`
/// (index 311; FACT, visitor `0x1408f0d70`, tooltip `FUN_140389520`).
pub const FISH_CATCH_COMPONENT: u64 = 0x26E;
/// The daily proc's component whose section 2 lists the fish (FACT, the dump).
const DAILY_COMPONENT: u64 = 0x7FA;

/// A fishing pole (module docs).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Pole {
    /// The liquids it fishes: its 0xD4 base tags (`water`, `lava`, ...).
    pub liquids: Vec<String>,
    /// 0x200 section 1 field 0: the projectile it casts.
    pub projectile: String,
    /// Field 2: the cast's cost.
    pub cost: f32,
    /// Field 3: the cast's speed (36 on all 24).
    pub speed: f32,
    /// Field 4: the cast's gravity (−46 on all 24).
    pub gravity: f32,
    /// The projectile's impact, its 0x146 field 0 (the `*_bobber_explosion`, holding 0x204).
    pub explosion: String,
    /// The bobber the explosion spawns, the prefab holding 0x206; empty when the chain reaches
    /// none.
    pub bobber: String,
    /// The bobber's 0x206 fields 8 to 11 as the file holds them: the two seeds (0x7FFFFFFF, "pick
    /// one") and the bite range's defaults.
    pub bobber_fields: ([i64; 2], [f32; 2]),
    /// Its model, 0x4A field 0: the part the authority hangs at the rig's `AP_pole` while it
    /// fishes (FACT `FUN_1406d36c0`); empty without one.
    pub blueprint: String,
}

impl Pole {
    /// Whether it fishes the liquid tagged `liquid`.
    #[must_use]
    pub fn fishes(&self, liquid: &str) -> bool {
        self.liquids.iter().any(|tag| tag == liquid)
    }
}

/// A fish item (module docs).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Fish {
    /// 0x62 field 9: 0 common, 1 uncommon, 2 rare.
    pub rarity: i64,
    /// Its 0xD4 tags.
    pub tags: Vec<String>,
    /// Its size in `fish/fish` (`KFishSize` 0 to 3), 0 where the table lacks it.
    pub size: i64,
    /// Its wall trophies in `fish/fish`, fields 1 to 3, by size class 1 to 3, as prefab keys;
    /// empty where the table lacks one.
    pub trophies: [String; 3],
}

impl Fish {
    /// The wall trophy a fish of size class `class` (0x26E field 1) yields at a Loot Collector:
    /// its row's field `class` for 1 to 3 (FACT `FUN_1407db2d0`); none for another class or an
    /// empty field.
    #[must_use]
    pub fn trophy(&self, class: i64) -> Option<&str> {
        let at = usize::try_from(class).ok()?.checked_sub(1)?;
        let trophy = self.trophies.get(at)?;
        (!trophy.is_empty()).then_some(trophy.as_str())
    }
}

/// A bait effect's keys and lasting (module docs).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct Bait {
    /// Section 0 field 4: how long it lasts, in seconds.
    pub seconds: f32,
    /// Section 1 field 0: the catches it lasts.
    pub uses: i64,
    /// Section 2 field 0: its row of `fishingraritydata`.
    pub rarity: i64,
    /// Section 2 field 1: its row of `fishtrophydata`.
    pub trophy: i64,
    /// Section 2 field 2: its row of `fishingspeeddata`.
    pub speed: i64,
}

/// A fishing pool's body (module docs).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Pool {
    /// Field 0: the least and most catches before it empties.
    pub catches: [i64; 2],
    /// Field 6: the server's table key, which no file holds.
    pub table: String,
    /// Field 7: the liquid it lies in.
    pub liquid: i64,
    /// Field 8: its row of `fishingraritydata` (8, always rare, on the shark pools).
    pub rarity: i64,
    /// The whole body, as its cell's block entity carries it (module docs).
    pub body: Vec<u8>,
}

/// Fishing's tables (module docs).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct FishingBook {
    /// The poles, by prefab key (`collections/fishing/basic_pole`).
    pub poles: BTreeMap<String, Pole>,
    /// The bite range in seconds by speed key.
    pub speeds: BTreeMap<i64, [f32; 2]>,
    /// The common, uncommon and rare shares by rarity key.
    pub rarities: BTreeMap<i64, Vec<f32>>,
    /// The no-trophy, basic, silver and gold shares by trophy key.
    pub trophies: BTreeMap<i64, Vec<f32>>,
    /// `fishweightdata` field 0: the size classes' shares, in class order.
    pub class_shares: Vec<f32>,
    /// `fishweightdata` field 1: the least and most pounds by fish size.
    pub weights: BTreeMap<i64, [f64; 2]>,
    /// The fish items, by prefab key (`item/fish/water/common_01`).
    pub fish: BTreeMap<String, Fish>,
    /// The open-liquid candidates by liquid tag, in file order.
    pub open: BTreeMap<String, Vec<String>>,
    /// The pool candidates by liquid tag, in file order.
    pub pooled: BTreeMap<String, Vec<String>>,
    /// The baits, by effect prefab key (`effects/fishingbait/bait_default`).
    pub baits: BTreeMap<String, Bait>,
    /// The pools, by prefab key (`placeable/fishingpools/water/normal_mix`).
    pub pools: BTreeMap<String, Pool>,
}

impl FishingBook {
    /// Reads every table of the module docs; an install that lacks one leaves it empty.
    ///
    /// # Errors
    ///
    /// [`Error`] when a file the install lists cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        let mut book = Self::default();
        let read = |path: &str| -> Result<Option<bytes::Bytes>, Error> {
            install.entry(path).map(|_| install.read(path)).transpose()
        };
        let keyed = |data: &Option<bytes::Bytes>, row: &mut dyn FnMut(i64, &Object<'_>)| {
            let doc = binfab::parse_sections(data.as_deref().unwrap_or_default());
            for object in doc.root().into_iter().flat_map(|root| objects(root, 0)) {
                row(int(object, 0).unwrap_or(-1), object);
            }
        };
        keyed(&read(SPEED_PATH)?, &mut |key, row| {
            let range = [float(row, 1), float(row, 2)];
            book.speeds
                .insert(key, range.map(Option::unwrap_or_default));
        });
        keyed(&read(RARITY_PATH)?, &mut |key, row| {
            book.rarities.insert(key, reals(row, 1));
        });
        keyed(&read(TROPHY_PATH)?, &mut |key, row| {
            book.trophies.insert(key, reals(row, 1));
        });
        if let Some(data) = read(WEIGHT_PATH)? {
            let doc = binfab::parse_sections(&data);
            if let Some(weights) = doc.root() {
                book.class_shares = reals(weights, 0);
                for band in objects(weights, 1) {
                    let range = [double(band, 1), double(band, 2)];
                    let key = int(band, 0).unwrap_or(-1);
                    book.weights
                        .insert(key, range.map(Option::unwrap_or_default));
                }
            }
        }
        let mut rows = BTreeMap::new();
        keyed(&read(FISH_SIZES_PATH)?, &mut |_, row| {
            let trophy = |field| prefab_key(&text(row, field));
            let row_of = (int(row, 4).unwrap_or(0), [1, 2, 3].map(trophy));
            rows.insert(prefab_key(&text(row, 0)), row_of);
        });
        for (entry, data) in install.scan(install.entries(&format!("{FISH_DIR}**.binfab"))?) {
            let path = prefab_key(entry.path());
            if let Some(def) = item_def(&path, &data?) {
                let (size, trophies) = rows.get(&path).cloned().unwrap_or_default();
                let (rarity, tags) = (def.rarity, def.tags);
                let fish = Fish {
                    rarity,
                    tags,
                    size,
                    trophies,
                };
                book.fish.insert(path, fish);
            }
        }
        for (entry, data) in install.scan(install.entries(CANDIDATES)?) {
            book.read_candidates(entry.path(), &data?);
        }
        for (entry, data) in install.scan(install.entries(&format!("{BAITS_DIR}**.binfab"))?) {
            if let Some(bait) = Bait::read(&data?) {
                book.baits.insert(prefab_key(entry.path()), bait);
            }
        }
        for (entry, data) in install.scan(install.entries(&format!("{POOLS_DIR}**.binfab"))?) {
            if let Some(pool) = Pool::read(&data?) {
                book.pools.insert(prefab_key(entry.path()), pool);
            }
        }
        let mut chain = BTreeMap::new();
        for (entry, data) in install.scan(install.entries(&format!("{POLES_DIR}**.binfab"))?) {
            chain.insert(prefab_key(entry.path()), Link::read(&data?));
        }
        for (path, link) in &chain {
            let Link::Pole(pole) = link else { continue };
            let mut pole = pole.clone();
            pole.explosion = next(&chain, &pole.projectile).unwrap_or_default();
            // At most the chain's three links: projectile, explosion, bobber.
            let mut at = pole.explosion.clone();
            for _ in 0..3 {
                match chain.get(&at) {
                    Some(Link::Bobber(fields)) => {
                        pole.bobber.clone_from(&at);
                        pole.bobber_fields = *fields;
                        break;
                    }
                    Some(Link::Spawns(spawned)) => at.clone_from(spawned),
                    _ => break,
                }
            }
            book.poles.insert(path.clone(), pole);
        }
        Ok(book)
    }

    /// Adds the list of the daily proc `data` at `path` when its name is
    /// `daily_fish_<liquid>_<pools|nonpools>_spawner` (the patron procs are not lists of their
    /// own).
    fn read_candidates(&mut self, path: &str, data: &[u8]) {
        let key = prefab_key(path);
        let name = key.rsplit('/').next().unwrap_or_default();
        let Some(name) = name.strip_prefix("daily_fish_") else {
            return;
        };
        let Some(name) = name.strip_suffix("_spawner") else {
            return;
        };
        let Some((liquid, kind)) = name.split_once('_') else {
            return;
        };
        let lists = match kind {
            "nonpools" => &mut self.open,
            "pools" => &mut self.pooled,
            _ => return,
        };
        let Ok(entity) = binfab::parse_entity(data) else {
            return;
        };
        let Some(daily) = entity.component(DAILY_COMPONENT) else {
            return;
        };
        let doc = binfab::parse_sections(daily);
        let Some(section) = doc.sections.get(2) else {
            return;
        };
        let fish = strings(section, 6)
            .into_iter()
            .map(|path| prefab_key(&path));
        lists.insert(liquid.to_owned(), fish.collect());
    }

    /// The pole `path`.
    #[must_use]
    pub fn pole(&self, path: &str) -> Option<&Pole> {
        self.poles.get(&prefab_key(path))
    }

    /// The fish `path`.
    #[must_use]
    pub fn fish(&self, path: &str) -> Option<&Fish> {
        self.fish.get(&prefab_key(path))
    }

    /// The bait effect `path`.
    #[must_use]
    pub fn bait(&self, path: &str) -> Option<&Bait> {
        self.baits.get(&prefab_key(path))
    }

    /// The pool `path`.
    #[must_use]
    pub fn pool(&self, path: &str) -> Option<&Pool> {
        self.pools.get(&prefab_key(path))
    }
}

/// One prefab of [`POLES_DIR`] as the chain reads it.
#[derive(Debug, Clone)]
enum Link {
    /// A pole.
    Pole(Pole),
    /// A bobber's 0x206 fields 8 to 11.
    Bobber(([i64; 2], [f32; 2])),
    /// Another link, what its 0x146 spawns.
    Spawns(String),
    /// Nothing the chain follows.
    Other,
}

impl Link {
    fn read(data: &[u8]) -> Self {
        let Ok(entity) = binfab::parse_entity(data) else {
            return Self::Other;
        };
        let doc = |wire| entity.component(wire).map(binfab::parse_sections);
        if let Some(pole) = doc(POLE_COMPONENT) {
            let Some(cast) = pole.sections.get(1) else {
                return Self::Other;
            };
            let tags = doc(TAGS_COMPONENT);
            let tags = tags.as_ref().and_then(|tags| tags.root());
            return Self::Pole(Pole {
                liquids: tags.map(|tags| strings(tags, 0)).unwrap_or_default(),
                projectile: prefab_key(&text(cast, 0)),
                cost: float(cast, 2).unwrap_or(0.0),
                speed: float(cast, 3).unwrap_or(1.0),
                gravity: float(cast, 4).unwrap_or(-15.0),
                blueprint: doc(super::MODEL_COMPONENT)
                    .and_then(|model| model.root().map(|root| text(root, 0)))
                    .unwrap_or_default(),
                ..Pole::default()
            });
        }
        if let Some(bobber) = doc(BOBBER_COMPONENT) {
            let bobber = bobber.root().cloned().unwrap_or_default();
            let seed = |n| whole(&bobber, n).unwrap_or(0);
            let time = |n| float(&bobber, n).unwrap_or(0.0);
            return Self::Bobber(([seed(8), seed(9)], [time(10), time(11)]));
        }
        let spawner = doc(SPAWNER_COMPONENT);
        match spawner.as_ref().and_then(|doc| doc.root()) {
            Some(spawner) if !text(spawner, 0).is_empty() => {
                Self::Spawns(prefab_key(&text(spawner, 0)))
            }
            _ => Self::Other,
        }
    }
}

/// What the link `path` of `chain` spawns.
fn next(chain: &BTreeMap<String, Link>, path: &str) -> Option<String> {
    match chain.get(path)? {
        Link::Spawns(spawned) => Some(spawned.clone()),
        _ => None,
    }
}

impl Bait {
    /// The bait of an effect prefab, `None` without a 0x7F2 of three sections.
    fn read(data: &[u8]) -> Option<Self> {
        let entity = binfab::parse_entity(data).ok()?;
        let doc = binfab::parse_sections(entity.component(BAIT_COMPONENT)?);
        let [base, uses, keys] = doc.sections.get(..3)? else {
            return None;
        };
        let key = |n| whole(keys, n).unwrap_or(0);
        Some(Self {
            seconds: float(base, 4).unwrap_or(0.0),
            uses: whole(uses, 0).unwrap_or(0),
            rarity: key(0),
            trophy: key(1),
            speed: key(2),
        })
    }
}

impl Pool {
    /// The pool of a placeable prefab, `None` when its 0x64 material holds no body.
    fn read(data: &[u8]) -> Option<Self> {
        let entity = binfab::parse_entity(data).ok()?;
        let doc = binfab::parse_sections(entity.component(PLACEMENT_COMPONENT)?);
        let material = (doc.sections.iter()).find_map(|section| section.get(0)?.as_object())?;
        let body = material.get(2).and_then(Value::as_object)?;
        let catches = wholes(body, 0);
        let mut whole_body = Vec::new();
        binfab::encode_object(body, &mut whole_body);
        Some(Self {
            catches: [0, 1].map(|at| catches.get(at).copied().unwrap_or(0)),
            table: text(body, 6),
            liquid: whole(body, 7).unwrap_or(0),
            rarity: whole(body, 8).unwrap_or(0),
            body: whole_body,
        })
    }
}

/// The floats of list field `number`.
fn reals(object: &Object<'_>, number: u64) -> Vec<f32> {
    let items = object.items(number).unwrap_or_default();
    items.iter().filter_map(Value::as_f32).collect()
}

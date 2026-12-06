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
//!   to 6 are the bait's own bonus ([`BaitBonus`]): f3 the uses it gives back, f4 the tag its
//!   fisher must hold, f5 the seconds between two and f6 its chance (FACT the values: `[1, 1]`,
//!   `bonus_bait_proc_tag`, 60, 0.15 on the crafted baits; INFERRED the reading, from the Depths'
//!   Better Lures, "Sometimes restores a lure when you catch a fish", which gives that tag).
//! - The nets, `item/fishing/nets/**`: an item's 0x7F8 section 1 its throw (f0 the projectile, f1
//!   its speed, f2 its gravity) and section 2 f0 its explosion, whose 0x7F6 holds the catch: f0 a
//!   reach, f1 the fish (5 by the schema's default; −3 on the shipped nets), f2 the cell kinds it
//!   fishes and f3 the flowing kinds with their still ones ([`Net`]; FACT the values, INFERRED f0
//!   and f1's −3).
//! - The daily bonus fish, `abilities/daily/daily_fish_*` ([`DAILY_PROCS`]): a splitter (0x5C) of
//!   one catch proc per liquid, open or pool, and Patron or not (0x1DE `patron`), each a pick of
//!   a drop of `<liquid>_<pools|nonpools>_daily_<rarity>_loot`, read as [`ProcPrefab`]s beside the
//!   Depths' own.
//! - The pools, `placeable/fishingpools/**`: the body of their 0x64 material (kind 179), field 0
//!   the catches before it empties, 6 the server's table key, 7 its liquid kind and 8 its rarity
//!   key. The body is kept whole too: a placed pool's cell carries it to the client, as a seed's
//!   does ([`super::plants`]; INFERRED, the official pool cells carry a body, `libretrv_world`'s
//!   decorations module docs).
//! - The Depths of the Angler's effects, `abilities/progression/fishing/*` ([`ProcPrefab`]): the
//!   catch procs (0x7FA) its upgrades wear and what they apply, an effect list (0x5C), a weighted
//!   pick (0x226) or a drop (0x1D4 with its 0x4E, or a loot tag of its 0xD4), each with its 0x1DE
//!   conditions. A proc's section 2 is read as the install fills it (FACT the values; INFERRED
//!   their reading): f1 the chance, f4 the `KFishingEvent`s it hears (1 Caught on every catch
//!   proc), f5 where (1 open liquid, 2 a pool, 3 both: the daily procs' 1 and 2 and the Aura's
//!   3), f6 the fish it hears (any when empty).

use std::collections::BTreeMap;

use serde::Serialize;

use super::catalog::{float, int, item_def, objects, strings, text};
use super::effects::{SPAWNER_COMPONENT, TAGS_COMPONENT, double, prefab_key, whole, wholes};
use super::items::PLACEMENT_COMPONENT;
use super::recipes::Requirement;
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
/// The catch proc, whose section 2 lists the fish a daily counts (FACT, the dump) and the
/// events a Depths effect hears (index 1021).
pub const CATCH_PROC_COMPONENT: u64 = 0x7FA;
/// Where the Depths of the Angler's effects live.
pub const PROCS_DIR: &str = "prefabs/abilities/progression/fishing/";
/// The daily bonus fish's procs (module docs).
pub const DAILY_PROCS: &str = "prefabs/abilities/daily/daily_fish_*.binfab";
/// Where the fishing nets live.
pub const NETS_DIR: &str = "prefabs/item/fishing/nets/";
/// A fishing net's item component (index 1020; FACT, the schema and the nets).
pub const NET_COMPONENT: u64 = 0x7F8;
/// A net explosion's catch (index 1019; FACT, the schema: a server-side component, no client
/// factory).
pub const NET_CATCH_COMPONENT: u64 = 0x7F6;
/// `KFishingEvent` Caught (FACT, the exe's value table).
pub const CAUGHT: i64 = 1;
/// A proc's f5 bit for a catch in open liquid, and for one in a pool (INFERRED, module docs).
pub const OPEN_CATCH: i64 = 1;
/// See [`OPEN_CATCH`].
pub const POOL_CATCH: i64 = 2;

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

/// A bait's own bonus, 0x7F2 section 2 fields 3 to 6 (module docs): on a catch of a fisher holding
/// `tag`, at `chance` and no sooner than `cooldown` seconds after the last, from `uses[0]` to
/// `uses[1]` uses given back.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct BaitBonus {
    /// Field 3: the least and most uses it gives back.
    pub uses: [i64; 2],
    /// Field 4: the tag its fisher must hold.
    pub tag: String,
    /// Field 5: seconds between two.
    pub cooldown: f64,
    /// Field 6: its chance, 0 to 1.
    pub chance: f64,
}

/// A fishing net (module docs): its throw and its explosion's catch.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Net {
    /// 0x7F8 section 1 field 0: the projectile it throws.
    pub projectile: String,
    /// Field 1: the throw's speed.
    pub speed: f32,
    /// Field 2: the throw's gravity.
    pub gravity: f32,
    /// Section 2 field 0: its explosion, which holds the catch.
    pub explosion: String,
    /// The explosion's 0x7F6 f0 (0.3 by the schema's default).
    pub reach: f32,
    /// f1, as the file holds it (5 by the schema's default).
    pub fish: i64,
    /// f2: the cell kinds it fishes.
    pub kinds: Vec<i64>,
    /// f3: each flowing kind with the still kind it is fished as.
    pub flows: Vec<[i64; 2]>,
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

/// A catch proc, 0x7FA (module docs): on an event of `events` of a catch where `kinds` lets in
/// and of a fish `fish` lists, at `chance`, `effect` goes on the fisher.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct CatchProc {
    /// Section 1 field 0: the effect it applies.
    pub effect: String,
    /// Section 2 field 0: seconds before it fires again (300 on the Pool Reset, 0 on the others;
    /// INFERRED a cooldown).
    pub cooldown: f64,
    /// Section 2 field 1: its chance, 0 to 1.
    pub chance: f64,
    /// Section 2 field 4: the `KFishingEvent`s it hears.
    pub events: Vec<i64>,
    /// Section 2 field 5: where, by [`OPEN_CATCH`] and [`POOL_CATCH`].
    pub kinds: i64,
    /// Section 2 field 6: the fish it hears, prefab keys; any when empty.
    pub fish: Vec<String>,
}

/// What a prefab of [`PROCS_DIR`] does when it goes on (module docs).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum ProcLink {
    /// A catch proc.
    Proc(CatchProc),
    /// 0x5C: each of these effects.
    Each(Vec<String>),
    /// 0x226: one of these by weight; an empty path is none.
    Pick(Vec<(String, f32)>),
    /// 0x1D4 with its 0x4E: `count` of `item` (f0, f5), else what the loot tag `tag` of its 0xD4
    /// holds.
    Drop {
        /// 0x4E f5, a prefab key; empty for a tag's drop.
        item: String,
        /// 0x4E f0.
        count: u32,
        /// The first tag of its 0xD4.
        tag: String,
    },
}

/// A prefab of [`PROCS_DIR`]: what it does, and the 0x1DE conditions that must all hold on its
/// holder for it to go on.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ProcPrefab {
    /// What it does.
    pub link: ProcLink,
    /// Its conditions.
    pub requires: Vec<Requirement>,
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
    /// The Depths of the Angler's effects and the daily bonus fish's, by prefab key
    /// (`abilities/progression/fishing/coin_spawner`).
    pub procs: BTreeMap<String, ProcPrefab>,
    /// The baits' own bonuses, by effect prefab key; a bait without one is not listed.
    pub bait_bonuses: BTreeMap<String, BaitBonus>,
    /// The nets, by item prefab key (`item/fishing/nets/all_liquids_all_pools/net`).
    pub nets: BTreeMap<String, Net>,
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
            let data = data?;
            if let Some(bait) = Bait::read(&data) {
                book.baits.insert(prefab_key(entry.path()), bait);
            }
            if let Some(bonus) = BaitBonus::read(&data) {
                book.bait_bonuses.insert(prefab_key(entry.path()), bonus);
            }
        }
        let mut catches = BTreeMap::new();
        for (entry, data) in install.scan(install.entries(&format!("{NETS_DIR}**.binfab"))?) {
            match NetLink::read(&data?) {
                Some(NetLink::Item(net)) => {
                    book.nets.insert(prefab_key(entry.path()), net);
                }
                Some(NetLink::Catch(net)) => {
                    catches.insert(prefab_key(entry.path()), net);
                }
                None => {}
            }
        }
        for net in book.nets.values_mut() {
            if let Some(caught) = catches.get(&net.explosion) {
                (net.reach, net.fish) = (caught.reach, caught.fish);
                net.kinds.clone_from(&caught.kinds);
                net.flows.clone_from(&caught.flows);
            }
        }
        for (entry, data) in install.scan(install.entries(&format!("{POOLS_DIR}**.binfab"))?) {
            if let Some(pool) = Pool::read(&data?) {
                book.pools.insert(prefab_key(entry.path()), pool);
            }
        }
        let procs_glob = format!("{PROCS_DIR}*.binfab");
        let procs = install.entries(&procs_glob)?;
        let daily = install.entries(DAILY_PROCS)?;
        for (entry, data) in install.scan(procs.into_iter().chain(daily)) {
            if let Some(proc) = ProcPrefab::read(&data?) {
                book.procs.insert(prefab_key(entry.path()), proc);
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
        let Some(daily) = entity.component(CATCH_PROC_COMPONENT) else {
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

    /// The Depths effect `path`.
    #[must_use]
    pub fn proc(&self, path: &str) -> Option<&ProcPrefab> {
        self.procs.get(&prefab_key(path))
    }

    /// The own bonus of the bait effect `path`.
    #[must_use]
    pub fn bait_bonus(&self, path: &str) -> Option<&BaitBonus> {
        self.bait_bonuses.get(&prefab_key(path))
    }

    /// The net item `path`.
    #[must_use]
    pub fn net(&self, path: &str) -> Option<&Net> {
        self.nets.get(&prefab_key(path))
    }
}

impl ProcPrefab {
    /// The prefab of `data`, `None` when it holds none of the links of [`ProcLink`].
    fn read(data: &[u8]) -> Option<Self> {
        let entity = binfab::parse_entity(data).ok()?;
        let doc = |wire| entity.component(wire).map(binfab::parse_sections);
        let requires = doc(super::REQUIREMENTS_COMPONENT).map_or_else(Vec::new, |doc| {
            let items = doc.root().and_then(|root| root.items(0));
            items
                .unwrap_or_default()
                .iter()
                .filter_map(Requirement::read)
                .collect()
        });
        let link = if let Some(doc) = doc(CATCH_PROC_COMPONENT) {
            let (applies, heard) = (doc.sections.get(1)?, doc.sections.get(2)?);
            ProcLink::Proc(CatchProc {
                effect: prefab_key(&text(applies, 0)),
                cooldown: double(heard, 0).unwrap_or(0.0),
                chance: double(heard, 1).unwrap_or(1.0),
                events: wholes(heard, 4),
                kinds: whole(heard, 5).unwrap_or(OPEN_CATCH),
                fish: strings(heard, 6)
                    .iter()
                    .map(|path| prefab_key(path))
                    .collect(),
            })
        } else if let Some(doc) = doc(super::RANDOM_EFFECT_COMPONENT) {
            let entries = objects(doc.sections.get(1)?, 0).map(|entry| {
                let path = text(entry, 0);
                let path = if path.is_empty() {
                    path
                } else {
                    prefab_key(&path)
                };
                (path, float(entry, 1).unwrap_or(0.0))
            });
            ProcLink::Pick(entries.collect())
        } else if let Some(doc) = doc(super::APPLY_EFFECTS_COMPONENT) {
            let each = strings(doc.sections.get(1)?, 0);
            ProcLink::Each(each.iter().map(|path| prefab_key(path)).collect())
        } else if doc(super::DROP_COMPONENT).is_some() {
            let table = doc(super::DROP_TABLE_COMPONENT)?;
            let table = table.root()?;
            let tags = doc(TAGS_COMPONENT);
            let tag = tags.as_ref().and_then(|tags| tags.root());
            let item = text(table, 5);
            ProcLink::Drop {
                item: if item.is_empty() {
                    item
                } else {
                    prefab_key(&item)
                },
                count: whole(table, 0).map_or(0, |count| u32::try_from(count).unwrap_or(0)),
                tag: tag
                    .and_then(|tags| strings(tags, 0).into_iter().next())
                    .unwrap_or_default(),
            }
        } else {
            return None;
        };
        Some(Self { link, requires })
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

impl BaitBonus {
    /// The bonus of a bait effect prefab, `None` without one: no tag, or no use to give back.
    fn read(data: &[u8]) -> Option<Self> {
        let entity = binfab::parse_entity(data).ok()?;
        let doc = binfab::parse_sections(entity.component(BAIT_COMPONENT)?);
        let keys = doc.sections.get(2)?;
        let uses = wholes(keys, 3);
        let bonus = Self {
            uses: [0, 1].map(|at| uses.get(at).copied().unwrap_or(0)),
            tag: text(keys, 4),
            cooldown: double(keys, 5).unwrap_or(0.0),
            chance: double(keys, 6).unwrap_or(0.0),
        };
        (!bonus.tag.is_empty() && bonus.uses[1] > 0).then_some(bonus)
    }
}

/// A prefab of [`NETS_DIR`] as the nets read it.
enum NetLink {
    /// A net item, its explosion's catch not yet read.
    Item(Net),
    /// A net explosion's catch.
    Catch(Net),
}

impl NetLink {
    fn read(data: &[u8]) -> Option<Self> {
        let entity = binfab::parse_entity(data).ok()?;
        let doc = |wire| entity.component(wire).map(binfab::parse_sections);
        if let Some(net) = doc(NET_COMPONENT) {
            let (throw, catch) = (net.sections.get(1)?, net.sections.get(2)?);
            return Some(Self::Item(Net {
                projectile: prefab_key(&text(throw, 0)),
                speed: float(throw, 1).unwrap_or(1.0),
                gravity: float(throw, 2).unwrap_or(-15.0),
                explosion: prefab_key(&text(catch, 0)),
                ..Net::default()
            }));
        }
        let catch = doc(NET_CATCH_COMPONENT)?;
        let catch = catch.root()?;
        let pairs = catch.items(3).unwrap_or_default().iter();
        let flows = pairs.filter_map(|pair| {
            let pair = pair.as_items()?;
            Some([pair.first()?.as_zigzag()?, pair.get(1)?.as_zigzag()?])
        });
        Some(Self::Catch(Net {
            reach: float(catch, 0).unwrap_or(0.3),
            fish: whole(catch, 1).unwrap_or(5),
            kinds: wholes(catch, 2),
            flows: flows.collect(),
            ..Net::default()
        }))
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

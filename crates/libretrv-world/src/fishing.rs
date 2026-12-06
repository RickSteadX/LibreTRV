//! Fishing: the cast and its resets, the catch the server draws, the bite clock both sides compute
//! and the liquid check of a cast. The tables are the install's ([`FishingBook`]); what the files
//! lack is data/fishing.yaml ([`FishingData`]). No code here names a fish.
//!
//! The cast ([`Cast`]; states 1 casting, 2 fishing, 3 reeling, FACT `KFishingState`), as trvd
//! hands its inputs over ([`FishInput`], [`crate::Registry::fish`]):
//!
//! - A begin of the bar's slot-27 pole by a live player in a hub or an adventure world (FACT: never
//!   type 11, `FUN_1406d4f20`) casts: state 1, which the others see as 0x202 f0 (the owner's client
//!   skips its own, FACT flag 0xA1). Else `CancelInteractionRPC` and `CancelFishing` to the owner.
//! - Its `SetAimDirection` throws the pole's projectile from the eye along normalize(aim + 0.4 up)
//!   at the pole's speed and gravity (FACT `FUN_1406d54f0`, `FUN_1406d5900`), told to every player
//!   present, the owner too (OBSERVED). Liquids stop it; its impact is the pole's explosion
//!   (0x146).
//! - The explosion's 0x204 asks for a liquid at its first tick (`Lure`): the first cell of its 0.1
//!   box whose liquid tag a pole the account owns carries, a pool by the cell beneath it (FACT
//!   `FUN_1406d7790`, `FUN_1406d3800`), bears the bobber on the liquid's top with 0x206 f8 to f11:
//!   two seeds ([`Instance::bobber_seeds`]) and the held bait's speed row, 0 without, times the
//!   day's and the Patron's factor (FACT `FUN_1406d7360`, [`FishingData::bite_factor`]). `SpawnedLure` goes to every player present ahead of state 2 (OBSERVED), and
//!   the cast keeps t0 and the [`bite_window`]. No liquid: a server reset.
//! - A begin in state 2 reels, caught when it falls inside the window (FACT `FUN_1406d4750`);
//!   `SetClientCasting (false)` in state 2 or 3 marks the reel the client's own. The reel's end
//!   with that mark is the client's own reset, no `CancelFishing`; without it, a server reset. A
//!   caught, marked reel lands its catch at its end, or at the server reset after `reel_end_s`
//!   (`Registry::land_catches`): the item drops for its fisher at the fished cell's centre as any
//!   loot does (OBSERVED: kind 92, tossed up, in the end frame), the bait loses a use (no message
//!   tells the uses), `SpawnedLoot` of the item's rarity goes to the fisher (FACT `FUN_1406d43e0`)
//!   and `ItemsFished` counts one, a boot too (FACT "Catch Fish (or Boots!)"). Rares follow the
//!   place: the fished cell's biome in an adventure world, else the world's kind.
//!   `SetClientCasting (true)` in any state but 1, or `false` in 0 or 1, is a mismatch (FACT
//!   `FUN_1406d5cb0`; ours for false in 1): a server reset, `CancelFishing` alone in state 0. The
//!   begin may come ahead of its `SetClientCasting`; either order reels.
//! - A server reset ends every other way a cast goes (`Instance::tick_fishing`): a begin in state
//!   1, an end of another interaction in state 2 (the client's move or underwater cancel, FACT
//!   `FUN_1406d4880`), the window's end, `cast_most_s` in state 1, `reel_end_s` in state 3, moving
//!   `move_cancel` across from the cast spot, death, a bobber gone, and the bar's pole changing
//!   (FACT 0x202 slot 34). It sends in one frame `CancelFishing` to the owner, then the others
//!   (OBSERVED), the others' state 0, and the projectile's, explosion's and bobber's removals. The
//!   owner's client resets only at `CancelFishing` or its own end (FACT), so it must never hold a
//!   bobber that is gone (docs/research/client-crashes.md). A hit's own `CancelFishing` resets its
//!   client. A leave takes the entities with the player. Each cast ends once.
//! - At 1 and 0 every player present is told the state: the pole hangs at the rig's `AP_pole` and
//!   the weapon is hidden until the reset (FACT `FUN_1406d36c0`, `FUN_1406d3b20`; OBSERVED), which
//!   trvd draws from [`Registry::fishing_pole`]. After the reset's state 0 the others are told
//!   `WORLD_AREA_TAG {0: "FishingPoolGroup"}` (OBSERVED S1; the owner's UNKNOWN, ours none). The
//!   cast's 0x24 `{0: 16}` is not sent.
//! - Each world's FishingService f0, the chance a lure nibbles before its bite (FACT
//!   `FUN_1406d6f70`), starts at 0 and rises every `nibble.every_s` by a step drawn in `step`, up
//!   to 1 (OBSERVED aw, na; [`Instance::nibble`]); every player present is told each rise.
//!
//! - The client predicts the cast, the bite and every animation, and holds no catch table: the
//!   catch, its loot and the bait's uses are the server's (FACT, 0x202's catch slots are empty).
//! - A cast fishes a cell whose liquid tag a pole the player owns carries in its 0xD4 tags, a
//!   pool's cell by the cell beneath it (FACT `FUN_1406d3800`, `FUN_140583800`): [`pole_fishes`].
//! - The bite starts at t0 + u(f8) × (f11 − f10) + f10 and its window ends u(f9) + 3 s later, 0.5 s
//!   more on the authority, u one xorshift128 step from the seed (FACT `FUN_1406d6b20`,
//!   `FUN_1406d7080`, `FUN_140554670`): [`bite_window`].
//! - A catch is drawn by liquid, pool, bait and place ([`Instance::draw_catch`]): without a bait a
//!   boot (FACT, the tutorial's text), with one the boot at data/fishing.yaml's odds (WIKI); then a
//!   rarity by the pool's or the bait's `fishingraritydata` row, a fish among the liquid's
//!   candidates of that rarity (the open list's rares by data/fishing.yaml's `rares` rows: the
//!   rod, the place and the fished cell's height; a pool's only its family's, a pools rod's own
//!   instead; a rod's tagged fish never with another pole), a size class by the bait's `fishtrophydata` row and a weight in that class's slice
//!   of the fish's band (INFERRED, `fishweightdata` field 0 the classes' shares; WIKI trophies the
//!   heaviest).
//! - A fishing pool (kind 179) is a placed pool item's cell, which carries the item's 0x64 body to
//!   the client (INFERRED; [`crate::BlockCatalog::with_bodies`]). A catch there draws by that body
//!   (FACT): its liquid (field 7), its rarity row (field 8) and its family's fish. Its count, drawn
//!   in field 0 at its first catch and never saved, drops by one a catch, and at 0 the cell becomes
//!   its liquid as a world edit (`Instance::fish_pool`; INFERRED from `KFishingEvent`
//!   PoolDeactivated). UNKNOWN: the real client's cast list has no 179, so whether it casts at a
//!   pool at all is unsettled; trvd takes the cast.
//! - A flowed cell ([`crate::flow`]) is fished as its still liquid: the lure and the catch read the
//!   cell the client is shown.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::kiwi::Cell;
use libretrv_content::tables::{Bait, Fish, FishingBook, Pool, item_rarity, prefab_key, slot_type};
use libretrv_store::WorldId;
use serde::Deserialize;
use tracing::{debug, warn};

use crate::ability_entities::EntitySpawn;
use crate::combat::Dice;
use crate::data::DataError;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::geom::BlockPos;
use crate::geom::Position;
use crate::instance::Instance;
use crate::inventory::{FishData, ItemData};
use crate::loot::{ItemStack, LootDrop};
use crate::registry::{Act, Registry};

/// The fishing pool's block kind, `fishingpool` (FACT `FUN_14056eca0`).
pub const FISHING_POOL: u16 = 179;

/// What the authority adds to the bite window's end (FACT `FUN_1406d7080`).
const AUTHORITY_GRACE: f64 = 0.5;

/// The seed value that tells the authority to pick one (FACT `FUN_1406d7360`).
const PICK_ONE: i32 = i32::MAX;

/// The version of every fish caught now (FACT `FUN_1405d8360`).
const VERSION: u32 = 1;

/// data/fishing.yaml, read and checked ([`crate::data::Data::fishing`]).
#[derive(Debug, Clone, PartialEq)]
pub struct FishingData {
    liquids: BTreeMap<u16, String>,
    honey: Honey,
    junk: Junk,
    birds: BTreeMap<String, Vec<String>>,
    waits: Waits,
    rods: BTreeMap<String, Rod>,
    rares: BTreeMap<String, Vec<RareRow>>,
    pools: BTreeMap<String, Vec<String>>,
    daily: Daily,
    nets: Nets,
    nibble: Nibble,
    /// The pole every player owns (ours, until Saltwater Sam's store is served).
    pub starter_pole: String,
    /// How long a cast may go without a lure before it is reset, in seconds (ours).
    pub cast_most_s: f32,
    /// How long after a reel with no end its catch lands, in seconds (ours).
    pub reel_end_s: f32,
    /// How far across (x and z) from its cast spot a fisher's reported position may go (ours).
    pub move_cancel: f32,
    bite: Bite,
}

/// data/fishing.yaml's `bite` ([`FishingData::bite_factor`]).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Bite {
    days: BTreeMap<i64, f32>,
    patron: f32,
    #[serde(rename = "src")]
    _src: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Honey {
    kinds: Vec<u16>,
    bit: u32,
    #[serde(rename = "src")]
    _src: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Junk {
    item: String,
    unbaited: f32,
    baited: f32,
    #[serde(rename = "src")]
    _src: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Waits {
    tags: Vec<String>,
    names: Vec<String>,
    #[serde(rename = "src")]
    _src: String,
}

/// A pole's own catches, data/fishing.yaml's `rods` (module docs).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Rod {
    tag: String,
    #[serde(default)]
    pools: bool,
}

/// A row of data/fishing.yaml's `rares` (module docs).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct RareRow {
    #[serde(default)]
    rod: Option<String>,
    #[serde(default)]
    at: Vec<String>,
    #[serde(default)]
    from: Option<i32>,
    #[serde(default)]
    to: Option<i32>,
    fish: Vec<String>,
}

impl RareRow {
    /// Whether it holds for a cast opening `rod` at `place` and `height`.
    fn holds(&self, rod: Option<&str>, place: &str, height: i32) -> bool {
        self.rod.as_deref().is_none_or(|own| Some(own) == rod)
            && (self.at.is_empty() || self.at.iter().any(|at| at == place))
            && self.from.is_none_or(|from| height >= from)
            && self.to.is_none_or(|to| height <= to)
    }
}

/// data/fishing.yaml's `daily` ([`FishingData::daily_splitter`]).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Daily {
    splitter: String,
    days: Vec<i64>,
    #[serde(rename = "src")]
    _src: String,
}

/// data/fishing.yaml's `nets` ([`crate::nets`]).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Nets {
    fish: u32,
    #[serde(rename = "src")]
    _src: String,
}

/// data/fishing.yaml's `nibble` ([`FishingData::nibble_step`]).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Nibble {
    every_s: f32,
    step: [f32; 2],
    #[serde(rename = "src")]
    _src: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FishingFile {
    liquids: BTreeMap<u16, String>,
    honey: Honey,
    junk: Junk,
    birds: BTreeMap<String, serde_norway::Value>,
    waits: Waits,
    rods: BTreeMap<String, serde_norway::Value>,
    rares: BTreeMap<String, serde_norway::Value>,
    pools: BTreeMap<String, serde_norway::Value>,
    starter_pole: String,
    cast_most_s: f32,
    reel_end_s: f32,
    move_cancel: f32,
    daily: Daily,
    nets: Nets,
    nibble: Nibble,
    bite: Bite,
}

impl FishingData {
    /// Reads and checks data/fishing.yaml's `text`.
    ///
    /// # Errors
    ///
    /// A [`DataError`] naming fishing.yaml: a text that does not parse, odds out of 0 to 1, a time
    /// or a bite factor not above 0, a bite or daily day out of 0 to 6, a rares list of no liquid
    /// of `liquids`, empty, or whose last row is not open to every cast, a row of no fish, a honey
    /// kind not in `liquids`, a nibble step out of 0 to 1, no net fish, or no `src`.
    pub(crate) fn parse(text: &str) -> Result<Self, DataError> {
        let fault = |what: String| DataError(format!("fishing.yaml: {what}"));
        let file: FishingFile = serde_norway::from_str(text).map_err(|e| fault(e.to_string()))?;
        let without_src = |map: BTreeMap<String, serde_norway::Value>, key: &str| {
            let has_src = map.get("src").and_then(serde_norway::Value::as_str);
            if !has_src.is_some_and(|src| !src.is_empty()) {
                return Err(fault(format!("{key}: no src")));
            }
            Ok(map.into_iter().filter(|(name, _)| name != "src"))
        };
        let mut rares = BTreeMap::new();
        for (liquid, rows) in without_src(file.rares, "rares")? {
            let rows: Vec<RareRow> = serde_norway::from_value(rows)
                .map_err(|e| fault(format!("rares.{liquid}: {e}")))?;
            let named = file.liquids.values().any(|name| *name == liquid);
            let open = |row: &RareRow| {
                row.rod.is_none() && row.at.is_empty() && row.from.is_none() && row.to.is_none()
            };
            if !named
                || !rows.last().is_some_and(open)
                || rows.iter().any(|row| row.fish.is_empty())
            {
                return Err(fault(format!(
                    "rares.{liquid}: no liquid of `liquids`, a last row not open to every cast or \
                     a row of no fish"
                )));
            }
            rares.insert(liquid, rows);
        }
        let mut birds = BTreeMap::new();
        for (pole, junk) in without_src(file.birds, "birds")? {
            let junk: Vec<String> =
                serde_norway::from_value(junk).map_err(|e| fault(format!("birds.{pole}: {e}")))?;
            if junk.is_empty() {
                return Err(fault(format!("birds.{pole}: no junk")));
            }
            birds.insert(pole, junk);
        }
        let mut rods = BTreeMap::new();
        for (pole, rod) in without_src(file.rods, "rods")? {
            let rod: Rod =
                serde_norway::from_value(rod).map_err(|e| fault(format!("rods.{pole}: {e}")))?;
            rods.insert(pole, rod);
        }
        let mut pools = BTreeMap::new();
        for (family, tags) in without_src(file.pools, "pools")? {
            let tags: Vec<String> = serde_norway::from_value(tags)
                .map_err(|e| fault(format!("pools.{family}: {e}")))?;
            pools.insert(family, tags);
        }
        let odds = [file.junk.unbaited, file.junk.baited];
        let odds = odds.into_iter().chain(file.nibble.step);
        let odds: Vec<f32> = odds.collect();
        let times = [
            file.cast_most_s,
            file.reel_end_s,
            file.move_cancel,
            file.nibble.every_s,
        ];
        let srcs = [
            &file.honey._src,
            &file.junk._src,
            &file.waits._src,
            &file.daily._src,
            &file.nets._src,
            &file.nibble._src,
        ];
        let days_fit = (file.daily.days.iter()).all(|day| (0..7).contains(day));
        let bite = &file.bite;
        let bite_fits = (bite.days.iter())
            .all(|(day, factor)| (0..7).contains(day) && *factor > 0.0)
            && bite.patron > 0.0
            && !bite._src.is_empty();
        let fits = odds.iter().all(|odds| (0.0..=1.0).contains(odds))
            && bite_fits
            && days_fit
            && file.nets.fish > 0
            && !file.daily.splitter.is_empty()
            && file.nibble.step[0] <= file.nibble.step[1]
            && times.iter().all(|time| *time > 0.0)
            && srcs.iter().all(|src| !src.is_empty())
            && (file.honey.kinds.iter()).all(|kind| file.liquids.contains_key(kind))
            && !file.junk.item.is_empty()
            && !file.starter_pole.is_empty();
        if !fits {
            return Err(fault(
                "odds out of 0 to 1, a time or bite factor not above 0, a bite or daily day out \
                 of 0 to 6, a honey kind not in `liquids`, an empty item, pole or splitter, no \
                 net fish, a nibble step out of order, or no src"
                    .to_owned(),
            ));
        }
        Ok(Self {
            liquids: file.liquids,
            honey: file.honey,
            junk: file.junk,
            birds,
            waits: file.waits,
            rods,
            rares,
            pools,
            daily: file.daily,
            nets: file.nets,
            nibble: file.nibble,
            starter_pole: file.starter_pole,
            cast_most_s: file.cast_most_s,
            reel_end_s: file.reel_end_s,
            move_cancel: file.move_cancel,
            bite: file.bite,
        })
    }

    /// What the bite range of a cast on `weekday` (Monday 0) is multiplied by, a Patron's for
    /// `patron`: the day's factor `v` (1 on a day the file leaves out), for a Patron `(v − 1) × p
    /// + 1` where `v` is 1 or more and `v / p` where it is less, `p` the Patron's (FACT
    /// `FUN_140663b80`, the Daily Bonus's `fishing` modifier, through `FUN_1406d7360`; the values
    /// are data/fishing.yaml's `bite`).
    #[must_use]
    pub fn bite_factor(&self, weekday: i64, patron: bool) -> f32 {
        let day = self.bite.days.get(&weekday).copied().unwrap_or(1.0);
        let patron = if patron { self.bite.patron } else { 1.0 };
        if day >= 1.0 {
            (day - 1.0) * patron + 1.0
        } else {
            day / patron
        }
    }

    /// The liquid tag of `cell` (`water`, `lava`, ...), the client's own list; `None` for a cell
    /// no pole fishes, honey included.
    #[must_use]
    pub fn liquid(&self, cell: Cell) -> Option<&str> {
        let honey = self.honey.kinds.contains(&cell.kind) && cell.data & self.honey.bit != 0;
        let name = self.liquids.get(&cell.kind).map(String::as_str);
        name.filter(|_| !honey)
    }

    /// The item a catch of nothing gives (the Old Boot).
    #[must_use]
    pub fn junk(&self) -> &str {
        &self.junk.item
    }

    /// The junk a catch of nothing with `pole` gives, drawn from `dice`: one of its `birds` row,
    /// else the boot.
    fn junk_of(&self, pole: Option<&str>, dice: &mut Dice) -> &str {
        let row = pole.and_then(|pole| self.birds.get(&prefab_key(pole)));
        let Some(row) = row.filter(|row| !row.is_empty()) else {
            return self.junk();
        };
        let at = usize::try_from(dice.roll() % row.len() as u64).unwrap_or(0);
        &row[at]
    }

    /// The splitter whose procs a catch on `weekday` (Monday 0) hears too, every day for
    /// `every_day` (a Bonus Week's); `None` on another day ([`crate::angler`]).
    #[must_use]
    pub fn daily_splitter(&self, weekday: i64, every_day: bool) -> Option<&str> {
        (every_day || self.daily.days.contains(&weekday)).then_some(self.daily.splitter.as_str())
    }

    /// The fish a net lands at a throw ([`crate::nets`]).
    #[must_use]
    pub fn net_fish(&self) -> u32 {
        self.nets.fish
    }

    /// How often a world's nibble chance rises, and the least and most of a rise
    /// ([`crate::Instance::nibble`]).
    #[must_use]
    pub fn nibble_step(&self) -> (Duration, [f32; 2]) {
        let every = Duration::try_from_secs_f32(self.nibble.every_s).unwrap_or(Duration::MAX);
        (every, self.nibble.step)
    }

    /// The names of the data that `book` lacks: the starter pole, a rod's pole, a rare row's fish
    /// (`item/fish/<name>`) and the daily splitter.
    #[must_use]
    pub fn unknown_in(&self, book: &FishingBook) -> Vec<String> {
        let poles = std::iter::once(&self.starter_pole).chain(self.rods.keys());
        let poles = poles.filter(|pole| book.pole(pole).is_none()).cloned();
        let rares = self.rares.values().flatten().flat_map(|row| &row.fish);
        let rares = rares.map(|name| format!("item/fish/{name}"));
        let rares = rares.filter(|fish| book.fish(fish).is_none());
        let splitter = std::iter::once(&self.daily.splitter);
        let splitter = splitter.filter(|path| book.proc(path).is_none()).cloned();
        poles.chain(rares).chain(splitter).collect()
    }

    /// The rod of the pole `pole` casts with ([`Rod`]).
    fn rod(&self, pole: Option<&str>) -> Option<&Rod> {
        self.rods.get(&prefab_key(pole?))
    }

    /// Whether the fish `path` may be drawn: not waiting for its rod or event. A fish of the tag
    /// of `rod`, the cast's, waits no more, in a pool only for a rod of pools.
    fn drawable(&self, path: &str, fish: &Fish, rod: Option<&Rod>, pooled: bool) -> bool {
        let name = path.rsplit('/').next().unwrap_or(path);
        let opened =
            |tag: &String| rod.is_some_and(|rod| rod.tag == *tag && (rod.pools || !pooled));
        let waits = (fish.tags.iter()).any(|tag| self.waits.tags.contains(tag) && !opened(tag))
            || self
                .waits
                .names
                .iter()
                .any(|part| name.contains(part.as_str()));
        !waits
    }

    /// The open-liquid rares of `liquid` for a cast opening `rod` at `place` and `height`: the fish
    /// of the first row that holds and names one `drawn` holds (module docs); `None`, every rare,
    /// when the data has no row for the liquid.
    fn rares_here(
        &self,
        liquid: &str,
        (rod, place, height): (Option<&str>, &str, i32),
        drawn: impl Fn(&str) -> bool,
    ) -> Option<Vec<String>> {
        let rows = self.rares.get(liquid)?;
        let paths = |row: &RareRow| -> Vec<String> {
            let paths = row.fish.iter().map(|name| format!("item/fish/{name}"));
            paths.filter(|path| drawn(path)).collect()
        };
        let held = rows.iter().filter(|row| row.holds(rod, place, height));
        Some(
            held.map(paths)
                .find(|paths| !paths.is_empty())
                .unwrap_or_default(),
        )
    }

    /// The species tags a pool's catches carry, by the first word of its file name that names a
    /// family; empty (every pool fish) for a family the data does not name.
    fn family(&self, pool: &str) -> &[String] {
        let name = pool.rsplit('/').next().unwrap_or(pool);
        let family = name.split('_').find_map(|word| self.pools.get(word));
        family.map_or(&[], Vec::as_slice)
    }
}

/// What a catch is drawn from ([`Instance::draw_catch`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Catch<'a> {
    /// The cast cell's kind; a pool's catch takes its body's liquid instead.
    pub liquid: u16,
    /// The pool's prefab key when the cast cell is a pool ([`FISHING_POOL`]).
    pub pool: Option<&'a str>,
    /// The bait the fisher holds, if any.
    pub bait: Option<Bait>,
    /// Where the bobber lies: the biome of its zone (biomes.yaml's names) or the world's kind
    /// (`hub`, `tower_lobby`).
    pub place: &'a str,
    /// The fished cell's height, its y.
    pub height: i32,
    /// The pole cast with, its prefab key; `None` for a net's catch, which draws no junk ahead
    /// of its fish ([`crate::nets`]).
    pub pole: Option<&'a str>,
}

/// The catch of `catch` (module docs): the junk item, or a fish with its weight, size class and
/// version 1.
pub(crate) fn draw(
    book: &FishingBook,
    data: &FishingData,
    catch: &Catch<'_>,
    dice: &mut Dice,
) -> ItemStack {
    let junk_first = catch.pole.is_some();
    let junk = |dice: &mut Dice| ItemStack::new(data.junk_of(catch.pole, dice), 1);
    let Some((liquid, pool)) = caught_in(book, data, catch) else {
        return junk(dice);
    };
    let odds = if catch.bait.is_some() {
        data.junk.baited
    } else {
        data.junk.unbaited
    };
    if junk_first && dice.unit() < odds {
        return junk(dice);
    }
    let rarity_key = pool.map_or(catch.bait.map_or(0, |bait| bait.rarity), |(_, p)| p.rarity);
    let rarity = share(row(&book.rarities, rarity_key), dice.unit());
    // The drawn rarity, else the ones below it, else those above (ours).
    let rarities = [
        item_rarity::COMMON,
        item_rarity::UNCOMMON,
        item_rarity::RARE,
    ];
    let drawn = i64::try_from(rarity).unwrap_or(0);
    let lower = rarities.iter().rev().filter(|&&r| r <= drawn);
    let order = lower.chain(rarities.iter().filter(|&&r| r > drawn));
    let found = fish_of(book, data, catch, (liquid, pool), order.copied(), dice);
    found.unwrap_or_else(|| junk(dice))
}

/// One more fish of `catch`'s liquid and pool of `rarity` alone, no boot (a Depths bonus,
/// [`crate::angler`]); none when it has none of that rarity.
pub(crate) fn draw_bonus(
    book: &FishingBook,
    data: &FishingData,
    catch: &Catch<'_>,
    rarity: i64,
    dice: &mut Dice,
) -> Option<ItemStack> {
    let caught = caught_in(book, data, catch)?;
    fish_of(book, data, catch, caught, [rarity].into_iter(), dice)
}

/// The liquid name and pool a catch of `catch` is drawn in; none for a cell of no liquid.
fn caught_in<'b, 'd, 'c>(
    book: &'b FishingBook,
    data: &'d FishingData,
    catch: &Catch<'c>,
) -> Option<(&'d str, Option<(&'c str, &'b Pool)>)> {
    let pool = catch.pool.and_then(|path| Some((path, book.pool(path)?)));
    let kind = pool.map_or(Some(catch.liquid), |(_, pool)| {
        u16::try_from(pool.liquid).ok()
    });
    let cell = Cell {
        kind: kind.unwrap_or(0),
        ..Cell::default()
    };
    Some((data.liquid(cell)?, pool))
}

/// A fish of the first rarity of `order` that `catch`'s candidates hold, with its weight, size
/// class and version 1; none when they hold none of them.
fn fish_of(
    book: &FishingBook,
    data: &FishingData,
    catch: &Catch<'_>,
    (liquid, pool): (&str, Option<(&str, &Pool)>),
    mut order: impl Iterator<Item = i64>,
    dice: &mut Dice,
) -> Option<ItemStack> {
    let candidates = candidates(book, data, catch, liquid, pool);
    let of = |r: i64| -> Vec<&(&String, &Fish)> {
        candidates
            .iter()
            .filter(|(_, fish)| fish.rarity == r)
            .collect()
    };
    let found = order.find_map(|r| Some(of(r)).filter(|found| !found.is_empty()))?;
    let pick = usize::try_from(dice.roll() % found.len() as u64).unwrap_or(0);
    let (path, fish) = *found[pick];
    let trophy_key = catch.bait.map_or(0, |bait| bait.trophy);
    let size = share(row(&book.trophies, trophy_key), dice.unit());
    let weight = weight(book, fish, size, dice.unit());
    let fish = FishData {
        weight,
        size: i32::try_from(size).unwrap_or(0),
        version: VERSION,
    };
    Some(ItemStack::new(path.clone(), 1).with_data(ItemData::Fish(fish)))
}

/// The fish a catch of `liquid` may be among: the liquid's open list, or for a pool every fish of
/// either list carrying `pool_<liquid>` and its family's species tags; drawable ones only, on the
/// open list the rares of `catch`'s row alone ([`FishingData::rares_here`]), and in a pool cast
/// with a rod of pools its fish as the rares where it has some.
fn candidates<'b>(
    book: &'b FishingBook,
    data: &FishingData,
    catch: &Catch<'_>,
    liquid: &str,
    pool: Option<(&str, &Pool)>,
) -> Vec<(&'b String, &'b Fish)> {
    let list = |lists: &'b BTreeMap<String, Vec<String>>| lists.get(liquid).into_iter().flatten();
    let known = |path: &'b String| Some((path, book.fish.get(path)?));
    let rod = data.rod(catch.pole);
    let drawable = |(path, fish): &(&String, &Fish)| data.drawable(path, fish, rod, pool.is_some());
    let rare = |fish: &Fish| fish.rarity == item_rarity::RARE;
    let Some((pool, _)) = pool else {
        let open: Vec<_> = list(&book.open)
            .filter_map(known)
            .filter(drawable)
            .collect();
        let tag = rod.map(|rod| rod.tag.as_str());
        let drawn = |path: &str| open.iter().any(|(own, fish)| *own == path && rare(fish));
        let here = data.rares_here(liquid, (tag, catch.place, catch.height), drawn);
        let kept = |(path, fish): &(&String, &Fish)| {
            !rare(fish) || here.as_ref().is_none_or(|here| here.contains(path))
        };
        return open.into_iter().filter(kept).collect();
    };
    let (pooled, family) = (format!("pool_{liquid}"), data.family(pool));
    let mut seen = BTreeSet::new();
    let all = list(&book.pooled).chain(list(&book.open));
    let all = all.filter(|path| seen.insert(path.as_str()));
    let all: Vec<_> = all
        .filter_map(known)
        .filter(drawable)
        .filter(|(_, fish)| fish.tags.contains(&pooled))
        .collect();
    let rods = rod.filter(|rod| rod.pools).map_or_else(Vec::new, |rod| {
        let own = all.iter().filter(|(_, fish)| fish.tags.contains(&rod.tag));
        own.copied().collect()
    });
    let holds = |(_, fish): &(&String, &Fish)| {
        let in_family = family.is_empty() || fish.tags.iter().any(|tag| family.contains(tag));
        let rod_own = rods.iter().any(|(_, own)| std::ptr::eq(*own, *fish));
        if rods.is_empty() {
            in_family
        } else if rare(fish) {
            rod_own
        } else {
            in_family && !rod_own
        }
    };
    all.iter().copied().filter(holds).collect()
}

/// The row `key` of `rows`, else row 0, else none.
fn row(rows: &BTreeMap<i64, Vec<f32>>, key: i64) -> &[f32] {
    let found = rows.get(&key).or_else(|| rows.get(&0));
    found.map_or(&[], Vec::as_slice)
}

/// The index whose share of `shares` (summed to 1 as they stand) `unit` falls in: the last with a
/// share past the end, 0 for no shares.
fn share(shares: &[f32], unit: f32) -> usize {
    let total: f32 = shares.iter().sum();
    let mut below = 0.0;
    for (at, part) in shares.iter().enumerate() {
        below += part / total;
        if unit < below {
            return at;
        }
    }
    shares.iter().rposition(|part| *part > 0.0).unwrap_or(0)
}

/// A fish of size class `class`'s weight in hundredths of a pound: `unit` across its class's slice
/// of its size's band (module docs).
fn weight(book: &FishingBook, fish: &Fish, class: usize, unit: f32) -> i32 {
    let band = (book.weights.get(&fish.size)).or_else(|| book.weights.get(&0));
    let [least, most] = band.copied().unwrap_or_default();
    let (lo, hi) = slice(&book.class_shares, class);
    let pounds = least + (lo + f64::from(unit) * (hi - lo)) * (most - least);
    (pounds * 100.0).round() as i32
}

/// The part of `[0, 1]` the size class `class` takes: its share's span among `shares`, summed to
/// 1 as they stand; the whole band without shares.
fn slice(shares: &[f32], class: usize) -> (f64, f64) {
    let total: f64 = shares.iter().copied().map(f64::from).sum();
    if total <= 0.0 || class >= shares.len() {
        return (0.0, 1.0);
    }
    let below: f64 = shares[..class].iter().copied().map(f64::from).sum();
    let own = f64::from(shares[class]);
    (below / total, (below + own) / total)
}

/// The catch data of the fish `path` given rather than caught (an admin's grant): version 1,
/// so it is not "Fermented", no trophy, and the middle of its size's band (ours); `None` for an
/// item `book` holds no fish of.
#[must_use]
pub fn given(book: &FishingBook, path: &str) -> Option<FishData> {
    let fish = book.fish(path)?;
    let band = (book.weights.get(&fish.size)).or_else(|| book.weights.get(&0));
    let [least, most] = band.copied().unwrap_or_default();
    Some(FishData {
        weight: ((least + most) * 50.0).round() as i32,
        size: 0,
        version: VERSION,
    })
}

/// Whether a player owning the poles `owned` may fish `cell`: a pole of them carries the liquid
/// tag of the cell, of `beneath` for a pool (module docs).
pub fn pole_fishes<'a>(
    book: &FishingBook,
    data: &FishingData,
    owned: impl IntoIterator<Item = &'a str>,
    cell: Cell,
    beneath: Cell,
) -> bool {
    let judged = if cell.kind == FISHING_POOL {
        beneath
    } else {
        cell
    };
    let Some(liquid) = data.liquid(judged) else {
        return false;
    };
    let mut poles = owned.into_iter().filter_map(|pole| book.pole(pole));
    poles.any(|pole| pole.fishes(liquid))
}

/// The bite window of a bobber laid at `t0` (seconds) with the seeds `f8`, `f9` and the range
/// `f10`..`f11`: its start and the authority's end, which holds the 0.5 s grace; the client's own
/// end is 0.5 s sooner (FACT, the exe's arithmetic in `f32`, module docs).
#[must_use]
pub fn bite_window(t0: f64, f8: i32, f9: i32, f10: f32, f11: f32) -> (f64, f64) {
    let start = unit_of(f8) * (f11 - f10) + f10;
    let start = t0 + f64::from(start);
    let end = start + f64::from(unit_of(f9) + 3.0) + AUTHORITY_GRACE;
    (start, end)
}

/// The exe's one xorshift128 step from `seed` as a unit in `(0, 1)` (FACT `FUN_140554670`,
/// `FUN_1405546b0`).
fn unit_of(seed: i32) -> f32 {
    let (x, w) = (123_456_789_u32, seed as u32);
    let t = x ^ (x << 11);
    let w = (((w >> 11) ^ t) >> 8) ^ w ^ t;
    (w as f32) * 2.328_306_4e-10 + 1.164_153_2e-10
}

/// A bobber's two seeds (0x206 fields 8 and 9), drawn over all 32 bits: a small seed would give a
/// bite at the same moment every cast, as one step reads its high bits. Never 0x7FFFFFFF, which
/// asks the authority to pick one.
pub(crate) fn bobber_seeds(dice: &mut Dice) -> (i32, i32) {
    let mut seed = || loop {
        let seed = (dice.roll() >> 32) as u32 as i32;
        if seed != PICK_ONE {
            return seed;
        }
    };
    (seed(), seed())
}

impl Instance {
    /// The catch of `catch` by this world's content and dice (module docs).
    pub fn draw_catch(&mut self, catch: &Catch<'_>) -> ItemStack {
        let content = Arc::clone(self.content());
        let data = content.data.fishing();
        draw(&content.fishing, data, catch, &mut self.sim.dice)
    }

    /// A new bobber's seeds from this world's dice: drawn over all 32 bits, never 0x7FFFFFFF
    /// (module docs).
    pub fn bobber_seeds(&mut self) -> (i32, i32) {
        bobber_seeds(&mut self.sim.dice)
    }
}

/// The bar's slot type of a fishing pole (FACT, 0x82 f0 27 on all 24 poles).
pub const POLE_SLOT: i64 = slot_type::FISHING_POLE;

/// A still liquid cell's data bit that makes its box whole, and a flowing one's that says it
/// falls (FACT `FUN_140585670`).
const FULL: u32 = 0x10;

/// A pole projectile's collision mask, the blocks alone, as the authority sets it (FACT
/// `FUN_1406d54f0`: 0xAE f6 1).
const CAST_MASK: i64 = 1;

/// How much of the up direction the aim takes before it is made a unit (FACT `FUN_1406d5900`).
const CAST_LIFT: f32 = 0.4;

/// The half-side of the box about a pole explosion the authority probes for a liquid (FACT
/// `FUN_1406d7790`: a 0.1 box).
const PROBE_HALF: f32 = 0.05;

/// How far above its liquid's top a bobber floats (OBSERVED: water's cell + 0.501).
const FLOAT: f32 = 0.001;

/// A pole's projectile or bobber, as its spawn carries it ([`crate::ability_entities::AbilityEntityView`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FishingSpawn {
    /// A pole's projectile, which liquids stop (INFERRED: the authority's group 0x1040 holds the
    /// bit the liquids' flags 0x1001 do, FACT `FUN_1406d54f0`): its pole's 0x200 f4 as its
    /// gravity, 0x2E f3.
    Projectile {
        /// Its gravity, in blocks per second squared.
        gravity: f32,
    },
    /// A bobber, 0x206 f8 to f11: its two seeds and its bite range in seconds, sent in its spawn
    /// (flags 0x20).
    Bobber {
        /// f8 and f9.
        seeds: [i32; 2],
        /// f10 and f11.
        range: [f32; 2],
    },
}

/// A reel that landed a catch (module docs): its fisher and the cell its bobber floated on, which
/// [`Registry::land_catches`] draws from and drops at.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Landed {
    pub(crate) fisher: SessionId,
    pub(crate) fished: (BlockPos, Cell),
    /// The pole cast with, its prefab key; `None` for a net's catch ([`crate::nets`]).
    pub(crate) pole: Option<String>,
}

/// A fished pool cell's catches left before it empties (module docs): drawn in its body's field 0
/// at its first catch, for the pool item `pool` (another pool's cell there draws anew).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PoolLeft {
    pool: String,
    left: i64,
}

/// A pole explosion's ask (module docs): its fisher, itself and where it stands.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Lure {
    pub(crate) fisher: SessionId,
    pub(crate) explosion: EntityId,
    pub(crate) at: [f32; 3],
}

/// What trvd hands the fishing of a player (module docs).
#[derive(Clone, Debug, PartialEq)]
pub enum FishInput {
    /// `BeginOrQueueInteraction` of the bar's slot-27 pole, which trvd checked.
    Begin {
        /// The pole's entity id, as the begin named it.
        item: u64,
        /// The interaction's counter.
        counter: i64,
        /// The pole's prefab key (`collections/fishing/basic_pole`).
        pole: String,
        /// The poles its account owns, which trvd fills in: their liquids are what it fishes
        /// (FACT `FUN_1406d3800`).
        owned: Vec<String>,
        /// What the bite range is multiplied by, which trvd fills in: the day's and the
        /// player's Patron's ([`FishingData::bite_factor`]).
        bite: f32,
    },
    /// The item RPC `SetClientCasting (bool)` on 0x200 (256).
    Casting(bool),
    /// The item RPC `SetAimDirection (vec3f aim)` on 0x200 (256).
    Aim([f32; 3]),
    /// `EndOrQueueInteraction` of a pole's begin.
    End {
        /// Its counter.
        counter: i64,
    },
}

/// `KFishingState` but none (FACT `0x141358580`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CastState {
    /// 1: the pole is out, the projectile not yet a bobber.
    Casting = 1,
    /// 2: the bobber floats.
    Fishing = 2,
    /// 3: reeling in.
    Reeling = 3,
}

/// A player's cast (module docs), from its begin to its one reset.
#[derive(Clone, Debug, PartialEq)]
pub struct Cast {
    /// Its state.
    pub state: CastState,
    /// The pole's prefab key.
    pub pole: String,
    /// The poles its account owned at the begin.
    owned: Vec<String>,
    /// What its bite range is multiplied by ([`FishInput::Begin`]).
    pub bite: f32,
    /// The cast's begin counter, whose late end changes nothing.
    counter: i64,
    /// Where the fisher stood at the begin.
    spot: [f32; 3],
    /// When it began.
    began: Instant,
    /// The pole's projectile, once born.
    pub projectile: Option<EntityId>,
    /// The pole's explosion, once born.
    pub explosion: Option<EntityId>,
    /// The bobber, once born.
    pub bobber: Option<EntityId>,
    /// The cell the bobber floats on and its cell then: a pool's catch reads its body.
    pub fished: Option<(BlockPos, Cell)>,
    /// When the bobber landed, t0.
    pub t0: Option<Instant>,
    /// The bite window, its start and the authority's end.
    pub window: Option<(Instant, Instant)>,
    /// When the reel began.
    reeled_at: Option<Instant>,
    /// Whether the reel's begin came inside the window, judged then.
    pub caught: bool,
    /// Whether the client's `SetClientCasting (false)` came with the reel.
    pub reeled_by_client: bool,
    /// A hit landed on the fisher, whose own `CancelFishing` went with it.
    pub(crate) hit: bool,
}

/// How a cast ends (module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ended {
    /// The server ends it: `CancelFishing` to its owner first.
    Server,
    /// The owner was told already, by a hit's `CancelFishing`.
    Told,
    /// The owner's client ended it itself, at the reel's end: a caught reel's catch lands.
    Client,
    /// The reel's end never came (data/fishing.yaml's `reel_end_s`): a server reset, and a
    /// caught reel's catch lands as at its end.
    Late,
}

impl Instance {
    /// `input` of `session`'s player's fishing at `now` (module docs): what the owner and the
    /// others are told; nothing for a player not here.
    pub(crate) fn fish_input(
        &mut self,
        session: SessionId,
        input: FishInput,
        now: Instant,
    ) -> Vec<Outgoing> {
        let Some(player) = self.player_state(session) else {
            return Vec::new();
        };
        let entity = player.entity;
        let mut events = Vec::new();
        if player.cast.as_ref().is_some_and(|cast| cast.hit) {
            events.extend(self.end_cast(session, Ended::Told));
        }
        let state = self.cast_of(session).map(|cast| cast.state);
        let mismatch = |this: &mut Self| match state {
            Some(_) => this.end_cast(session, Ended::Server),
            // The exe's own rule in state 0 (FACT `FUN_1406d5cb0`): nothing to take down.
            None => vec![Outgoing::new(
                session,
                WorldEvent::FishingCancelled { player: entity },
            )],
        };
        match (input, state) {
            (
                FishInput::Begin {
                    counter,
                    pole,
                    owned,
                    bite,
                    ..
                },
                None,
            ) => {
                events.extend(self.begin_cast(session, (counter, pole, owned, bite), now));
            }
            (FishInput::Begin { counter, pole, .. }, Some(CastState::Fishing))
                if self.cast_of(session).is_some_and(|cast| cast.pole == pole) =>
            {
                // The reel, judged at its begin (FACT `FUN_1406d4750`, `FUN_1406d6f10`).
                if let Some(cast) = self.cast_mut(session) {
                    let window = cast.window;
                    cast.caught = window.is_some_and(|(start, end)| start < now && now < end);
                    (cast.state, cast.counter) = (CastState::Reeling, counter);
                    cast.reeled_at = Some(now);
                }
                events.extend(self.tell_state(session, CastState::Reeling as i64));
            }
            // A begin while casting cancels (FACT `FUN_1406d5df0`), as does one while reeling,
            // or of another pole.
            (FishInput::Begin { .. }, Some(_)) => events.extend(mismatch(self)),
            (FishInput::Casting(true), Some(CastState::Casting)) => {}
            (FishInput::Casting(false), Some(CastState::Fishing | CastState::Reeling)) => {
                if let Some(cast) = self.cast_mut(session) {
                    cast.reeled_by_client = true;
                }
            }
            // FACT: true in any state but 1, false in state 0; ours: false in state 1.
            (FishInput::Casting(_), _) => events.extend(mismatch(self)),
            (FishInput::Aim(aim), Some(CastState::Casting)) => {
                events.extend(self.throw_cast(session, aim, now));
            }
            (FishInput::Aim(_), _) | (FishInput::End { .. }, None | Some(CastState::Casting)) => {}
            (FishInput::End { counter }, Some(_))
                if self
                    .cast_of(session)
                    .is_some_and(|cast| cast.counter == counter) =>
            {
                let reeled = self
                    .cast_of(session)
                    .is_some_and(|cast| cast.state == CastState::Reeling && cast.reeled_by_client);
                // The cast's own end comes late, or the reel ends: the client resets itself
                // (FACT `FUN_1406d59d0`) and a caught reel's catch lands.
                if reeled {
                    events.extend(self.end_cast(session, Ended::Client));
                } else if self
                    .cast_of(session)
                    .is_some_and(|cast| cast.state == CastState::Reeling)
                {
                    events.extend(self.end_cast(session, Ended::Server));
                }
            }
            // An end of another begin while the bobber floats: the client ended by itself (its
            // own move or underwater cancel, FACT `FUN_1406d4880`).
            (FishInput::End { .. }, Some(_)) => {
                events.extend(self.end_cast(session, Ended::Server))
            }
        }
        events
    }

    /// The fishing's part of the tick at `now` (module docs): the pole explosions' asks, then each
    /// cast's timeouts and backstops.
    pub(crate) fn tick_fishing(&mut self, now: Instant) -> Vec<Outgoing> {
        let mut events = self.raise_nibble(now);
        for lure in std::mem::take(&mut self.sim.lures) {
            events.extend(self.land_lure(&lure, now));
        }
        let data = Arc::clone(self.content());
        let data = data.data.fishing();
        let casting = Duration::from_secs_f32(data.cast_most_s);
        let reeling = Duration::from_secs_f32(data.reel_end_s);
        let ending: Vec<(SessionId, Ended)> = (self.sim.players.iter())
            .filter_map(|(&session, player)| {
                let cast = player.cast.as_ref()?;
                // Across only: a boat's rider bobs.
                let [x, _, z] = player.position.to_array();
                let moved = (x - cast.spot[0]).hypot(z - cast.spot[2]);
                let bobbed = cast
                    .bobber
                    .is_some_and(|id| self.sim.ents.spawned.contains_key(&id));
                let ended = if cast.hit {
                    Ended::Told
                } else if player.death.is_some()
                    || moved > data.move_cancel
                    || (cast.state != CastState::Casting && !bobbed)
                {
                    Ended::Server
                } else {
                    let timed_out = match cast.state {
                        CastState::Casting => now >= cast.began + casting,
                        CastState::Fishing => cast.window.is_none_or(|(_, end)| now > end),
                        CastState::Reeling => cast.reeled_at.is_none_or(|at| now >= at + reeling),
                    };
                    if !timed_out {
                        return None;
                    }
                    if cast.state == CastState::Reeling {
                        Ended::Late
                    } else {
                        Ended::Server
                    }
                };
                Some((session, ended))
            })
            .collect();
        for (session, ended) in ending {
            events.extend(self.end_cast(session, ended));
        }
        events
    }

    /// The nibble chance raised as far as `now` ([`FishingData::nibble_step`]): a step drawn
    /// evenly for each period passed, up to 1; every player present told once of the new chance.
    fn raise_nibble(&mut self, now: Instant) -> Vec<Outgoing> {
        let content = Arc::clone(self.content());
        let step = content.data.fishing().nibble_step();
        let start = self.nibble.0;
        let risen = nibble_at(self.nibble, now, step, &mut self.sim.dice);
        self.nibble = risen;
        if risen.0 == start {
            return Vec::new();
        }
        self.to_all(&WorldEvent::NibbleRose { chance: risen.0 })
    }

    /// This world's nibble chance (module docs).
    #[must_use]
    pub fn nibble(&self) -> f32 {
        self.nibble.0
    }

    /// `session`'s player's cast taken down by the server at once (module docs): its bar's pole
    /// changed.
    pub(crate) fn stop_fishing(&mut self, session: SessionId) -> Vec<Outgoing> {
        self.end_cast(session, Ended::Server)
    }

    fn cast_of(&self, session: SessionId) -> Option<&Cast> {
        self.player_state(session)?.cast.as_ref()
    }

    fn cast_mut(&mut self, session: SessionId) -> Option<&mut Cast> {
        self.player_mut(session)?.cast.as_mut()
    }

    /// The begin of a cast of `pole` by `session`'s player owning `owned`, its bite range times
    /// `bite`, at `now`: refused with `CancelInteractionRPC` and `CancelFishing` to the owner
    /// unless it lives in a hub or an adventure world (FACT: never type 11, `FUN_1406d4f20`) and
    /// the pole is the install's; else state 1, which the others see.
    fn begin_cast(
        &mut self,
        session: SessionId,
        (counter, pole, owned, bite): (i64, String, Vec<String>, f32),
        now: Instant,
    ) -> Vec<Outgoing> {
        let content = Arc::clone(self.content());
        let world = crate::converters::world_type(self.kind());
        let Some(player) = self.player_mut(session) else {
            return Vec::new();
        };
        let entity = player.entity;
        if !player.in_play() || !matches!(world, 10 | 12) || content.fishing.pole(&pole).is_none() {
            debug!(%session, "a cast refused");
            let to = crate::abilities::CancelTo::Owner;
            let cancel = WorldEvent::InteractionCancelled {
                player: entity,
                counter,
                to,
            };
            let reset = WorldEvent::FishingCancelled { player: entity };
            return vec![
                Outgoing::new(session, cancel),
                Outgoing::new(session, reset),
            ];
        }
        player.cast = Some(Cast {
            state: CastState::Casting,
            pole,
            owned,
            bite,
            counter,
            spot: player.position.to_array(),
            began: now,
            projectile: None,
            explosion: None,
            bobber: None,
            fished: None,
            t0: None,
            window: None,
            reeled_at: None,
            caught: false,
            reeled_by_client: false,
            hit: false,
        });
        debug!(%session, "a cast began");
        self.tell_state(session, CastState::Casting as i64)
    }

    /// The projectile of `session`'s cast thrown along `aim` at `now`, once (FACT
    /// `FUN_1406d54f0`, `FUN_1406d5900`): from the eye as the engine's throws leave, along
    /// normalize(aim + 0.4 up) at its pole's 0x200 f3, falling at its f4, the blocks its mask and
    /// liquids stopping it. The engine flies it, and its impact is the pole's explosion (0x146).
    fn throw_cast(&mut self, session: SessionId, aim: [f32; 3], now: Instant) -> Vec<Outgoing> {
        let content = Arc::clone(self.content());
        let Some(cast) = self
            .cast_of(session)
            .filter(|cast| cast.projectile.is_none())
        else {
            return Vec::new();
        };
        let Some(pole) = content.fishing.pole(&cast.pole) else {
            return Vec::new();
        };
        let lifted = [aim[0], aim[1] + CAST_LIFT, aim[2]];
        let Some(way) = crate::ability_entities::unit(lifted) else {
            return Vec::new();
        };
        let (sim, blocks) = self.sim_and_blocks();
        let Some(player) = sim.players.get(&session) else {
            return Vec::new();
        };
        let entity = player.entity;
        let origin = sim.throw_origin(&blocks, player, way, now);
        let spawn = EntitySpawn {
            yaw: Some(way[0].atan2(way[2])),
            velocity: way.map(|axis| axis * pole.speed),
            gravity: Some(pole.gravity),
            mask: Some(CAST_MASK),
            fishing: Some(FishingSpawn::Projectile {
                gravity: pole.gravity,
            }),
            ..EntitySpawn::new(&pole.projectile, origin, entity)
        };
        let events = sim.spawn_at(&blocks, spawn, now, 0);
        let thrown = born(&events, &pole.projectile);
        if let Some(cast) = self.cast_mut(session) {
            cast.projectile = thrown;
        }
        events
    }

    /// A pole explosion's ask taken up at `now` (FACT `FUN_1406d7790`): the first cell of its 0.1
    /// box whose liquid a pole of the fisher's owns fishes ([`pole_fishes`]) bears the bobber on
    /// its top, with the bite seeds and the held bait's speed row (0 without, FACT
    /// `FUN_1406d7360`), and `SpawnedLure` to the owner; none resets the cast. Nothing for a
    /// fisher no longer casting (its explosion goes by itself).
    fn land_lure(&mut self, lure: &Lure, now: Instant) -> Vec<Outgoing> {
        let session = lure.fisher;
        let content = Arc::clone(self.content());
        let Some(player) = self.player_state(session) else {
            return Vec::new();
        };
        let (entity, bait) = (player.entity, player.held_bait(now).map(|bait| bait.keys));
        let Some(cast) = (player.cast.as_ref()).filter(|cast| cast.state == CastState::Casting)
        else {
            return Vec::new();
        };
        let bite = cast.bite;
        let pole = content
            .fishing
            .pole(&cast.pole)
            .cloned()
            .unwrap_or_default();
        let found = self.lure_cell(&cast.owned, lure.at);
        if let Some(cast) = self.cast_mut(session) {
            cast.explosion = Some(lure.explosion);
        }
        let Some((pos, cell)) = found.filter(|_| !pole.bobber.is_empty()) else {
            debug!(%session, "a cast landed on no liquid its poles fish");
            return self.end_cast(session, Ended::Server);
        };
        let speed = bait.map_or(0, |bait| bait.speed);
        let range = content.fishing.speeds.get(&speed).copied();
        // The day's and the Patron's factor, on both ends of the range it sends and judges by
        // (FACT `FUN_1406d7360`).
        let range = range
            .unwrap_or(pole.bobber_fields.1)
            .map(|secs| secs * bite);
        let (f8, f9) = self.bobber_seeds();
        // A cell's height in the world.
        let top = pos.y as f32 + liquid_top(content.data.liquids(), cell) + FLOAT;
        let spawn = EntitySpawn {
            parent: Some(lure.explosion),
            fishing: Some(FishingSpawn::Bobber {
                seeds: [f8, f9],
                range,
            }),
            ..EntitySpawn::new(&pole.bobber, [lure.at[0], top, lure.at[2]], entity)
        };
        let (sim, blocks) = self.sim_and_blocks();
        let mut events = sim.spawn_at(&blocks, spawn, now, 0);
        let Some(bobber) = born(&events, &pole.bobber) else {
            events.extend(self.end_cast(session, Ended::Server));
            return events;
        };
        let (start, end) = bite_window(0.0, f8, f9, range[0], range[1]);
        let after = |secs: f64| now + Duration::try_from_secs_f64(secs).unwrap_or_default();
        if let Some(cast) = self.cast_mut(session) {
            cast.state = CastState::Fishing;
            (cast.bobber, cast.fished, cast.t0) = (Some(bobber), Some((pos, cell)), Some(now));
            cast.window = Some((after(start), after(end)));
        }
        debug!(%session, bite_s = start, window_end_s = end, "a bobber floats");
        // To every player present, ahead of the state (OBSERVED; a copy takes it in state 1 alone,
        // FACT `FUN_1406d4640`).
        let spawned = WorldEvent::LureSpawned {
            player: entity,
            lure: bobber,
        };
        events.extend(self.to_all(&spawned));
        events.extend(self.tell_state(session, CastState::Fishing as i64));
        events
    }

    /// The first cell of the 0.1 box about `at` whose liquid a pole of `owned` fishes, with its
    /// cell, the box's own cell first (module docs).
    fn lure_cell(&self, owned: &[String], at: [f32; 3]) -> Option<(BlockPos, Cell)> {
        let content = self.content();
        let open = self.is_open();
        let cell_of = |p: [f32; 3]| {
            BlockPos::new(
                p[0].floor() as i32,
                p[1].floor() as i32,
                p[2].floor() as i32,
            )
        };
        let mut cells = vec![cell_of(at)];
        for dx in [-PROBE_HALF, PROBE_HALF] {
            for dy in [-PROBE_HALF, PROBE_HALF] {
                for dz in [-PROBE_HALF, PROBE_HALF] {
                    let pos = cell_of([at[0] + dx, at[1] + dy, at[2] + dz]);
                    if !cells.contains(&pos) {
                        cells.push(pos);
                    }
                }
            }
        }
        let owned = || owned.iter().map(String::as_str);
        cells.into_iter().find_map(|pos| {
            let cell = self.cell_at(pos, open)?;
            let below = pos
                .offset(0, -1, 0)
                .and_then(|below| self.cell_at(below, open));
            let data = content.data.fishing();
            pole_fishes(
                &content.fishing,
                data,
                owned(),
                cell,
                below.unwrap_or_default(),
            )
            .then_some((pos, cell))
        })
    }

    /// The one reset of `session`'s cast (module docs): `CancelFishing` to its owner first, then to
    /// the others, when the server ends it, then the others' state 0, then its projectile,
    /// explosion and bobber gone; a reel caught in the window and marked the client's own, at its
    /// end or past `reel_end_s`, leaves its catch to land ([`Landed`]).
    /// Nothing for a player not casting, so a cast ends once.
    fn end_cast(&mut self, session: SessionId, ended: Ended) -> Vec<Outgoing> {
        let Some(player) = self.player_mut(session) else {
            return Vec::new();
        };
        let entity = player.entity;
        let Some(cast) = player.cast.take() else {
            return Vec::new();
        };
        let reeled = cast.state == CastState::Reeling && cast.caught && cast.reeled_by_client;
        if matches!(ended, Ended::Client | Ended::Late) && reeled {
            let landed = cast.fished.map(|fished| Landed {
                fisher: session,
                fished,
                pole: Some(cast.pole.clone()),
            });
            self.sim.catches.extend(landed);
        }
        let mut events = Vec::new();
        if matches!(ended, Ended::Server | Ended::Late) {
            // The owner first, then every other present, as the official timeout's (OBSERVED) and a
            // hit's (`PlayerHurt`) go.
            let cancel = WorldEvent::FishingCancelled { player: entity };
            let others = self.sessions().filter(|&to| to != session);
            events.extend(Outgoing::each(
                std::iter::once(session).chain(others),
                &cancel,
            ));
        }
        events.extend(self.tell_state(session, 0));
        let others = self.sessions().filter(|&to| to != session);
        events.extend(Outgoing::each(others, &WorldEvent::FishingAreaTag));
        for id in [cast.projectile, cast.explosion, cast.bobber]
            .into_iter()
            .flatten()
        {
            events.extend(self.sim.despawn(id));
        }
        debug!(%session, ?ended, "a cast ended");
        events
    }

    /// `session`'s player's fishing state `state` to every player present, the owner first:
    /// trvd sends it to the others alone (module docs) and follows the pole in the hand by the
    /// owner's.
    fn tell_state(&self, session: SessionId, state: i64) -> Vec<Outgoing> {
        let Some(player) = self.player_state(session) else {
            return Vec::new();
        };
        let event = WorldEvent::FishingState {
            player: player.entity,
            state,
        };
        let others = self.sessions().filter(|&to| to != session);
        Outgoing::each(std::iter::once(session).chain(others), &event).collect()
    }
}

impl Instance {
    /// The catch of `landed` drawn at `now` (module docs): the item and where it drops, the centre
    /// of the fished cell; `None` for a fisher no longer here. A pool's cell draws by its body
    /// ([`Instance::pool_at`]).
    fn draw_landed(
        &mut self,
        landed: &Landed,
        angler: Option<&crate::angler::Angler>,
        now: Instant,
    ) -> Option<(Vec<ItemStack>, Position)> {
        let (pos, cell) = landed.fished;
        let player = self.player_state(landed.fisher)?;
        let bait = player.held_bait(now).map(|bait| bait.keys);
        let place = self.place_at(pos);
        let pool = self.pool_at(pos);
        let catch = Catch {
            liquid: cell.kind,
            pool: pool.as_deref(),
            bait,
            place: &place,
            height: pos.y,
            pole: landed.pole.as_deref(),
        };
        let stack = self.draw_catch(&catch);
        let mut items = Vec::new();
        // A boot fires nothing (ours: the procs' Caught is a fish's, so no bait no Marks).
        let fish = self.content().fishing.fish(&stack.prefab).is_some();
        if let Some(angler) = angler.filter(|_| fish) {
            let heard = (crate::angler::CAUGHT, stack.prefab.as_str());
            let extras = self.angler_fires(landed.fisher, angler, &catch, heard, now);
            items.extend(self.angler_gives(&catch, extras));
        }
        items.insert(0, stack);
        Some((items, Position::centre_of(pos)))
    }

    /// What `angler`'s procs hearing `(event, fish)` of `session`'s player's `catch` give
    /// ([`crate::angler`]), drawn from this world's dice.
    fn angler_fires(
        &mut self,
        session: SessionId,
        angler: &crate::angler::Angler,
        catch: &Catch<'_>,
        (event, fish): (i64, &str),
        now: Instant,
    ) -> Vec<crate::angler::Extra> {
        let content = Arc::clone(self.content());
        let data = content.data.fishing();
        let liquid = caught_in(&content.fishing, data, catch).map_or("", |(liquid, _)| liquid);
        let heard = crate::angler::Heard {
            event,
            fish,
            pooled: catch.pool.is_some(),
            liquid,
        };
        let Some(player) = self.sim.players.get_mut(&session) else {
            return Vec::new();
        };
        let cooling = (&mut player.angler_cooling, now);
        angler.fire(&content.fishing, heard, &mut self.sim.dice, cooling)
    }

    /// The stacks `extras` give beside `catch` ([`crate::angler`]).
    fn angler_gives(
        &mut self,
        catch: &Catch<'_>,
        extras: Vec<crate::angler::Extra>,
    ) -> Vec<ItemStack> {
        use crate::angler::Extra;
        let content = Arc::clone(self.content());
        let data = content.data.fishing();
        let mut items = Vec::new();
        for extra in extras {
            match extra {
                Extra::Item(prefab, count) => items.push(ItemStack::new(prefab, count)),
                Extra::Fish(rarity) => items.extend(draw_bonus(
                    &content.fishing,
                    data,
                    catch,
                    rarity,
                    &mut self.sim.dice,
                )),
                Extra::Tag(tag) => {
                    let zone = u8::try_from(self.sim.level).unwrap_or(u8::MAX);
                    let at = crate::loot_tags::RollAt::new(0, zone);
                    let seed = self.sim.dice.roll();
                    let tags = crate::loot_tags::LootTags::builtin();
                    items.extend(tags.roll(&[tag], at, seed, &content).items);
                }
                Extra::Refill => {}
            }
        }
        items
    }

    /// The pool item whose cell stands at `pos` (its prefab key), when the install's book holds
    /// its body: a placed pool's block, as its item places it ([`crate::BlockCatalog::with_bodies`]).
    fn pool_at(&self, pos: BlockPos) -> Option<String> {
        let id = self.block_at(pos).id()?;
        let path = &self.content().blocks.get(id)?.key.path;
        self.content().fishing.pool(path).map(|_| prefab_key(path))
    }

    /// One catch off the pool at `pos` fished by `session`'s player (module docs): its count drawn
    /// in its body's field 0 at its first catch, and at 0 the cell becomes its body's liquid (field
    /// 7) as a world edit under the fisher's permit. Where the fisher may not edit, the pool stays
    /// and draws its count anew. Nothing for a cell that is no pool.
    pub(crate) fn fish_pool(
        &mut self,
        session: SessionId,
        pos: BlockPos,
        angler: Option<&crate::angler::Angler>,
        now: Instant,
    ) -> Vec<Outgoing> {
        let content = Arc::clone(self.content());
        let Some((path, pool)) = (self.pool_at(pos))
            .and_then(|path| Some((path.clone(), content.fishing.pool(&path)?.clone())))
        else {
            return Vec::new();
        };
        let held = self.sim.pools.remove(&pos).filter(|held| held.pool == path);
        let draw = |dice: &mut Dice| {
            let [least, most] = pool.catches;
            let span = u64::try_from(most - least + 1).unwrap_or(1).max(1);
            least + i64::try_from(dice.roll() % span).unwrap_or(0)
        };
        let mut left = match held {
            Some(held) => held.left,
            None => draw(&mut self.sim.dice),
        } - 1;
        // A Pool Reset that fires keeps it ([`crate::angler`]).
        if let Some(angler) = angler.filter(|_| left <= 0) {
            let catch = Catch {
                liquid: FISHING_POOL,
                pool: Some(&path),
                bait: None,
                place: "",
                height: pos.y,
                pole: None,
            };
            let heard = (crate::angler::POOL_EMPTIED, "");
            let fired = self.angler_fires(session, angler, &catch, heard, now);
            if fired.contains(&crate::angler::Extra::Refill) {
                debug!(%session, "a pool reset kept a pool");
                left = draw(&mut self.sim.dice);
            }
        }
        if left > 0 {
            let left = PoolLeft { pool: path, left };
            self.sim.pools.insert(pos, left);
            return Vec::new();
        }
        let blocks = &content.blocks;
        let liquid = blocks.palette_block(pool.liquid, 0, 0);
        let Some(player) = self.player_state(session) else {
            return Vec::new();
        };
        let permit = crate::guard::authorize_block(
            &self.rules(),
            player.account,
            pos,
            crate::EditCause::Place,
        );
        let (Some(liquid), Ok(permit)) = (liquid, permit) else {
            debug!(%session, "an emptied pool stays: no liquid block, or not the fisher's to edit");
            return Vec::new();
        };
        let block = crate::Block::Palette(liquid);
        if !self.write_block(&permit, block) {
            return Vec::new();
        }
        debug!(%session, "a pool emptied");
        let change = crate::BlockChange { pos, block };
        self.tell_changes(vec![change], None)
    }

    /// Where the cell `pos` lies, for its catch's rares: its zone's biome in an adventure world,
    /// else the world's kind (`hub`, `tower_lobby`, ...).
    fn place_at(&self, pos: BlockPos) -> String {
        let ground = self.adventure_ground();
        let biome = ground.as_ref().and_then(|ground| {
            let zone = ground.zone_at(pos.x, pos.z)?;
            Some(ground.recipe().zones.get(zone)?.biome.name())
        });
        biome.unwrap_or(self.kind().as_str()).to_owned()
    }

    /// One use of the bait `session`'s player holds at `now` spent on a catch, `restored` given
    /// back, never past the bait's uses ([`Registry::bait_restore`]): at its last its effect ends;
    /// nothing without one.
    pub(crate) fn spend_bait(
        &mut self,
        session: SessionId,
        restored: i64,
        now: Instant,
    ) -> Vec<Outgoing> {
        let content = Arc::clone(self.content());
        let Some(player) = self.player_mut(session) else {
            return Vec::new();
        };
        let holder = player.entity;
        let Some(bait) = player.bait.as_mut().filter(|bait| bait.holds(now)) else {
            return Vec::new();
        };
        let most = bait.keys.uses.max(bait.uses_left);
        bait.uses_left = (bait.uses_left - 1 + restored.max(0)).min(most);
        if bait.uses_left > 0 {
            return Vec::new();
        }
        player.bait = None;
        let held = self.sim.effects.on(holder);
        let baits = held.filter(|held| content.fishing.bait(&held.prefab).is_some());
        let ended = baits.map(|held| held.id).collect();
        self.sim.end_effects(ended, true)
    }
}

/// A nibble chance and its next rise, `(chance, next)`, raised as far as `now` by `(every, [least,
/// most])` ([`FishingData::nibble_step`]): a step drawn evenly from `dice` for each period passed,
/// up to 1; the first rise one period after the first look.
fn nibble_at(
    (mut chance, next): (f32, Option<Instant>),
    now: Instant,
    (every, [least, most]): (Duration, [f32; 2]),
    dice: &mut Dice,
) -> (f32, Option<Instant>) {
    let mut next = next.unwrap_or(now + every);
    while now >= next && chance < 1.0 {
        chance = (chance + least + (most - least) * dice.unit()).min(1.0);
        next += every;
    }
    (chance, Some(next))
}

/// The height of `cell`'s liquid above its bottom (FACT `FUN_14055cb20`, `FUN_140585630`): whole
/// when it is full or falls, a flowing level's sixteenths, else still water's half (INFERRED for
/// the other still kinds and a pool).
fn liquid_top(liquids: &crate::flow::Liquids, cell: Cell) -> f32 {
    if cell.data & FULL != 0 && cell.kind != FISHING_POOL {
        return 1.0;
    }
    let level = cell.data & 0xF;
    if liquids.is_flowing(cell.kind) && level > 0 {
        return level as f32 / 16.0;
    }
    0.5
}

/// The id of the entity of `prefab` the spawn `events` tell first: the one that spawn made.
fn born(events: &[Outgoing], prefab: &str) -> Option<EntityId> {
    let prefab = prefab_key(prefab);
    events.iter().find_map(|out| match &out.event {
        WorldEvent::AbilityEntitySpawned(view) if prefab_key(&view.prefab) == prefab => {
            Some(view.entity)
        }
        _ => None,
    })
}

impl Registry {
    /// `input` of `session`'s player's fishing at `now` (`Instance::fish_input`, module docs),
    /// then the catch its reel's end landed (`Registry::land_catches`); nothing for a player in
    /// no world.
    pub fn fish(&mut self, session: SessionId, input: FishInput, now: Instant) -> Vec<Outgoing> {
        let Some(world) = self.world_of(session) else {
            return Vec::new();
        };
        let mut events = self
            .located_mut(session)
            .map(|instance| instance.fish_input(session, input, now))
            .unwrap_or_default();
        events.extend(self.land_catches(world, now));
        events
    }

    /// The catches the reels of `world` landed, at `now` (module docs). A drop that fails is logged
    /// and pays nothing.
    pub(crate) fn land_catches(&mut self, world: WorldId, now: Instant) -> Vec<Outgoing> {
        let mut events = self.land_nets(world, now);
        let Some(instance) = self.instance_mut(world) else {
            return events;
        };
        for landed in std::mem::take(&mut instance.sim.catches) {
            let fisher = landed.fisher;
            let angler = self.angler(fisher, now);
            let Some(instance) = self.instance_mut(world) else {
                break;
            };
            let Some((items, at)) = instance.draw_landed(&landed, angler.as_ref(), now) else {
                continue;
            };
            let Some(player) = instance.player_state(fisher).map(|player| player.entity) else {
                continue;
            };
            let caught_prefab = items[0].prefab.clone();
            let def = self.content().items.get(&caught_prefab);
            let rarity = def.map_or(0, |def| def.rarity);
            debug!(%fisher, prefab = %caught_prefab, extras = items.len() - 1, "a catch landed");
            let drop = LootDrop {
                owner: fisher,
                at,
                items,
            };
            match self.drop_loot(world, drop, now) {
                Ok(outcome) => events.extend(outcome.events),
                Err(error) => {
                    warn!(%fisher, %error, "a catch's drop failed");
                    continue;
                }
            }
            let fish = self.content().fishing.fish(&caught_prefab).is_some();
            let restored = if fish {
                self.bait_restore(fisher, now)
            } else {
                0
            };
            if let Some(instance) = self.instance_mut(world) {
                events.extend(instance.spend_bait(fisher, restored, now));
            }
            let caught = WorldEvent::FishCaught { player, rarity };
            events.push(Outgoing::new(fisher, caught));
            if let Some(instance) = self.instance_mut(world) {
                let pos = landed.fished.0;
                events.extend(instance.fish_pool(fisher, pos, angler.as_ref(), now));
            }
            self.note_act(fisher, Act::Fished(caught_prefab));
        }
        events
    }

    /// `session`'s player's cast taken down at once, `CancelFishing` first (module docs): its bar's
    /// pole changed. Nothing for one not casting.
    pub fn stop_fishing(&mut self, session: SessionId) -> Vec<Outgoing> {
        self.located_mut(session)
            .map(|instance| instance.stop_fishing(session))
            .unwrap_or_default()
    }

    /// The nibble chance of `session`'s player's world ([`Instance::nibble`]).
    #[must_use]
    pub fn fishing_nibble(&self, session: SessionId) -> Option<f32> {
        Some(self.instance(self.world_of(session)?)?.nibble())
    }

    /// `session`'s player's cast, if it casts.
    #[must_use]
    pub fn cast(&self, session: SessionId) -> Option<Cast> {
        self.player(session)?.cast.clone()
    }

    /// The pole `session`'s player casts with, its prefab key, from its begin to its reset: the
    /// one in its hand, which the others see.
    #[must_use]
    pub fn fishing_pole(&self, session: SessionId) -> Option<&str> {
        Some(self.player(session)?.cast.as_ref()?.pole.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A book of the install's shape for lava and water: their open lists' commons, uncommons and
    /// rares as 103-457 holds them in part, water's pool list with a rod-only fish, the radiant
    /// shardine, two pools and the odds.
    fn book() -> FishingBook {
        let mut book = FishingBook::default();
        let fish = |rarity, tags: &[&str], size| Fish {
            rarity,
            tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
            size,
            ..Fish::default()
        };
        let lava = [
            ("item/fish/lava/common_01", fish(0, &["common_01"], 0)),
            ("item/fish/lava/common_04", fish(0, &["common_04"], 3)),
            (
                "item/fish/lava/uncommon_bottle",
                fish(1, &["uncommonfish"], 1),
            ),
            ("item/fish/lava/rare_ancient", fish(2, &["rarefish"], 2)),
            ("item/fish/lava/rare_hub", fish(2, &["rarefish"], 2)),
            ("item/fish/lava/rare_sky", fish(2, &["rarefish"], 2)),
            (
                "item/fish/enchanted/rare_lava_turtle",
                fish(2, &["turtlerarefish"], 0),
            ),
        ];
        let water = [
            ("item/fish/water/common_01", fish(0, &["common_01"], 0)),
            (
                "item/fish/water/uncommon_radiantshardine",
                fish(1, &["radiantfish"], 0),
            ),
            ("item/fish/water/rare_ancient", fish(2, &["rarefish"], 1)),
        ];
        for (liquid, list) in [("lava", &lava[..]), ("water", &water[..])] {
            let paths = list.iter().map(|(path, _)| (*path).to_owned());
            book.open.insert(liquid.to_owned(), paths.collect());
            for (path, fish) in list {
                book.fish.insert((*path).to_owned(), fish.clone());
            }
        }
        let pooled = [
            (
                "item/fish/water/common_coral",
                fish(0, &["pools_water_common", "pool_water", "pool_coral"], 0),
            ),
            (
                "item/fish/water/rare_shark",
                fish(2, &["rarefish", "pool_water", "pool_shark"], 3),
            ),
            (
                "item/fish/enchanted/rare_goblinfish",
                fish(2, &["crabrarefish", "pool_water"], 0),
            ),
        ];
        let paths = pooled.iter().map(|(path, _)| (*path).to_owned());
        book.pooled.insert("water".to_owned(), paths.collect());
        book.fish
            .extend(pooled.map(|(path, fish)| (path.to_owned(), fish)));
        // The mix pool at the shark's rarity row, to draw its rares.
        for name in ["normal_shark_rare", "normal_mix"] {
            let pool = Pool {
                catches: [3, 5],
                table: String::new(),
                liquid: 19,
                rarity: 8,
                body: Vec::new(),
            };
            book.pools
                .insert(format!("placeable/fishingpools/water/{name}"), pool);
        }
        book.rarities.insert(0, vec![0.86, 0.135, 0.005]);
        book.rarities.insert(8, vec![0.0, 0.0, 1.0]);
        book.trophies.insert(0, vec![0.975, 0.015, 0.0075, 0.0025]);
        book.trophies.insert(7, vec![0.0, 0.75, 0.2, 0.05]);
        book.class_shares = vec![0.95, 0.03, 0.015, 0.005];
        let bands = [[1.0, 20.0], [5.0, 40.0], [15.0, 70.0], [25.0, 120.0]];
        book.weights = (0..).zip(bands).collect();
        book
    }

    fn data() -> &'static FishingData {
        crate::data::Data::builtin().fishing()
    }

    #[test]
    fn a_catch_draws_from_its_liquid_and_bait() {
        let (book, data) = (book(), data());
        let mut dice = Dice::default();
        let lure = Bait {
            seconds: 7_200.0,
            uses: 100,
            rarity: 0,
            trophy: 0,
            speed: 3,
        };
        let cast = |liquid, bait, place| Catch {
            liquid,
            pool: None,
            bait,
            place,
            height: 100,
            pole: Some("collections/fishing/basic_pole"),
        };
        // Without a bait every catch is the boot, flowing water's too.
        for _ in 0..100 {
            let caught = draw(&book, data, &cast(65, None, "peaceful"), &mut dice);
            assert_eq!(
                (caught.prefab.as_str(), &caught.data),
                ("item/fishing/boot", &ItemData::Plain)
            );
        }
        // With the Lure in lava: lava fish, the boot about 2.5 % of the time, never a rod-only
        // fish, and the rares of the place alone (the default's away from the hub).
        let mut boots = 0;
        for place in ["dragon", "hub"] {
            for _ in 0..1_000 {
                let caught = draw(&book, data, &cast(69, Some(lure), place), &mut dice);
                if caught.prefab == "item/fishing/boot" {
                    boots += 1;
                    continue;
                }
                assert!(
                    caught.prefab.starts_with("item/fish/lava/"),
                    "{}",
                    caught.prefab
                );
                let rare = [
                    "rare_sky",
                    if place == "hub" {
                        "rare_ancient"
                    } else {
                        "rare_hub"
                    },
                ];
                assert!(
                    !rare.iter().any(|name| caught.prefab.ends_with(name)),
                    "{place}"
                );
            }
        }
        assert!((25..=75).contains(&boots), "{boots} boots in 2,000");
        // A trophy bait in water: every class, each fish's weight inside its class's slice of
        // its size's band, version 1.
        let trophy = Bait { trophy: 7, ..lure };
        let mut classes = BTreeSet::new();
        for _ in 0..1_000 {
            let caught = draw(&book, data, &cast(19, Some(trophy), "fae"), &mut dice);
            let ItemData::Fish(fish) = caught.data else {
                assert_eq!(caught.prefab, "item/fishing/boot");
                continue;
            };
            assert_eq!(fish.version, 1);
            let size = book.fish[&caught.prefab].size;
            let [least, most] = book.weights[&size];
            let class = usize::try_from(fish.size).unwrap();
            let (lo, hi) = slice(&book.class_shares, class);
            let pounds = f64::from(fish.weight) / 100.0;
            let (low, high) = (least + lo * (most - least), least + hi * (most - least));
            assert!(
                low - 0.005 <= pounds && pounds <= high + 0.005,
                "{pounds} in {class}"
            );
            classes.insert(fish.size);
        }
        assert_eq!(classes, BTreeSet::from([1, 2, 3]));
        // A pool: its body's liquid and rarity row, its family's fish alone, never the rod-only
        // goblinfish of its list.
        for pool in ["normal_shark_rare", "normal_mix"] {
            let pool = format!("placeable/fishingpools/water/{pool}");
            let at = Catch {
                pool: Some(&pool),
                ..cast(FISHING_POOL, Some(lure), "hub")
            };
            for _ in 0..200 {
                let caught = draw(&book, data, &at, &mut dice);
                let shark = caught.prefab == "item/fish/water/rare_shark";
                assert!(
                    shark || caught.prefab == "item/fishing/boot",
                    "{}",
                    caught.prefab
                );
            }
        }

        // The bite window of these seeds as the exe computes it (from the decompile, not this
        // code):
        // u(f8)=0.028441624715924263 u(f9)=0.7963563203811646
        // start=t0+8.142208099365234 end(client)=t0+11.93856430053711
        // end(authority)=t0+12.43856430053711
        let (start, end) = bite_window(0.0, 0xDEAD_BEEF_u32 as i32, 0x1234_5678, 8.0, 13.0);
        assert!((start - 8.142_208_099_365_234).abs() < 1e-9, "{start}");
        assert!((end - 12.438_564_300_537_11).abs() < 1e-9, "{end}");
        for _ in 0..10_000 {
            let (f8, f9) = bobber_seeds(&mut dice);
            assert!(f8 != i32::MAX && f9 != i32::MAX);
        }

        // The cast's check: the basic pole fishes water, flowing too, but not lava or honey; the
        // dragon pole lava; a pool by the cell beneath it.
        let mut poles = FishingBook::default();
        let pole = |liquids: &[&str]| libretrv_content::tables::Pole {
            liquids: liquids.iter().map(|tag| (*tag).to_owned()).collect(),
            ..Default::default()
        };
        poles
            .poles
            .insert("collections/fishing/basic_pole".into(), pole(&["water"]));
        poles.poles.insert(
            "collections/fishing/dragon_pole".into(),
            pole(&["lava", "water"]),
        );
        let cell = |kind, data| Cell {
            kind,
            data,
            light: 0,
        };
        let fishes = |owned: &[&str], at, beneath| {
            pole_fishes(&poles, data, owned.iter().copied(), at, beneath)
        };
        let basic = ["collections/fishing/basic_pole"];
        let both = [
            "collections/fishing/basic_pole",
            "collections/fishing/dragon_pole",
        ];
        assert!(fishes(&basic, cell(65, 3), cell(0, 0)));
        assert!(!fishes(&basic, cell(67, 0), cell(0, 0)));
        assert!(fishes(&both, cell(69, 0x18), cell(0, 0)));
        assert!(!fishes(&both, cell(80, 0x20), cell(0, 0)), "honey");
        assert!(fishes(&basic, cell(FISHING_POOL, 0), cell(19, 0)));
        assert!(!fishes(&basic, cell(FISHING_POOL, 0), cell(67, 0)));
    }

    /// A rod opens its own catches: the enchanted rods' rares by height and place where a row
    /// names them, the crab rod's in a pool alone, never with a plain pole; the open rares follow
    /// the rows by place and height; the bird rod's junk is its own; the daily splitter answers on
    /// its days; a world's nibble chance rises a step each period, up to 1.
    #[test]
    fn a_rod_opens_its_own_catches_and_the_rares_follow_place_and_height() {
        let (mut book, data) = (book(), data());
        let fish = |tags: &[&str]| Fish {
            rarity: item_rarity::RARE,
            tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
            ..Fish::default()
        };
        let water = [
            (
                "item/fish/enchanted/rare_gryphon",
                fish(&["enchantedrarefish"]),
            ),
            (
                "item/fish/enchanted/rare_merqubesly",
                fish(&["enchantedrarefish"]),
            ),
            ("item/fish/water/rare_zebrafish", fish(&["rarefish"])),
        ];
        for (path, fish) in water {
            book.open.get_mut("water").unwrap().push(path.to_owned());
            book.fish.insert(path.to_owned(), fish);
        }
        // A bait whose rarity row draws rares alone.
        book.rarities.insert(9, vec![0.0, 0.0, 1.0]);
        let rare_bait = Bait {
            seconds: 60.0,
            uses: 100,
            rarity: 9,
            trophy: 0,
            speed: 0,
        };
        let mut dice = Dice::default();
        let caught = |book: &FishingBook, pole, place, height, dice: &mut Dice| {
            let catch = Catch {
                liquid: 19,
                pool: None,
                bait: Some(rare_bait),
                place,
                height,
                pole: Some(pole),
            };
            let mut seen = BTreeSet::new();
            for _ in 0..200 {
                let stack = draw(book, data, &catch, dice);
                if stack.prefab != "item/fishing/boot" {
                    seen.insert(stack.prefab.rsplit('/').next().unwrap().to_owned());
                }
            }
            seen
        };
        let names = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
        let (basic, sword) = (
            "collections/fishing/basic_pole",
            "collections/fishing/sword_pole",
        );
        let sets: BTreeSet<String> = names(&["rare_zebrafish"]);
        assert_eq!(caught(&book, basic, "sea", 10, &mut dice), sets);
        assert_eq!(
            caught(&book, basic, "sea", 100, &mut dice),
            names(&["rare_ancient"])
        );
        assert_eq!(
            caught(&book, basic, "fae", 250, &mut dice),
            names(&["rare_ancient"])
        );
        assert_eq!(
            caught(&book, sword, "fae", 250, &mut dice),
            names(&["rare_gryphon"])
        );
        assert_eq!(
            caught(&book, sword, "sea", 10, &mut dice),
            names(&["rare_merqubesly"])
        );
        assert_eq!(
            caught(&book, sword, "fae", 100, &mut dice),
            names(&["rare_ancient"])
        );

        // The crab rod takes the pool's rares for its own; a plain pole never draws them.
        let pool = "placeable/fishingpools/water/normal_shark_rare";
        let pooled = |pole| {
            let catch = Catch {
                liquid: FISHING_POOL,
                pool: Some(pool),
                bait: Some(rare_bait),
                place: "hub",
                height: 10,
                pole: Some(pole),
            };
            let mut dice = Dice::default();
            let mut seen = BTreeSet::new();
            for _ in 0..200 {
                let stack = draw(&book, data, &catch, &mut dice);
                seen.insert(stack.prefab.rsplit('/').next().unwrap().to_owned());
            }
            seen.remove("boot");
            seen
        };
        assert_eq!(pooled(basic), names(&["rare_shark"]));
        assert_eq!(
            pooled("collections/fishing/crab_pole"),
            names(&["rare_goblinfish"])
        );

        // The Tweeting Trawler's junk is its own.
        let junk = Catch {
            liquid: 19,
            pool: None,
            bait: None,
            place: "hub",
            height: 10,
            pole: Some("collections/fishing/bird_pole"),
        };
        let stack = draw(&book, data, &junk, &mut dice);
        assert!(
            stack.prefab.starts_with("item/fishing/birdrod/"),
            "{}",
            stack.prefab
        );

        // Gathering Day is Tuesday, and every day of a Bonus Week.
        let splitter = Some("abilities/daily/daily_fish_spawners_splitter");
        assert_eq!(data.daily_splitter(1, false), splitter);
        assert_eq!(data.daily_splitter(0, false), None);
        assert_eq!(data.daily_splitter(0, true), splitter);

        // The nibble: nothing at the first look, a step of 0.01 to 0.03 a period, 1 at the most.
        let (every, step) = data.nibble_step();
        let start = Instant::now();
        let first = nibble_at((0.0, None), start, (every, step), &mut dice);
        assert_eq!(first, (0.0, Some(start + every)));
        let (chance, next) = nibble_at(first, start + every, (every, step), &mut dice);
        assert!((0.01..=0.03).contains(&chance), "{chance}");
        assert_eq!(next, Some(start + every * 2));
        let later = start + every * 1_000;
        assert_eq!(
            nibble_at((chance, next), later, (every, step), &mut dice).0,
            1.0
        );
    }
}

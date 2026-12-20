//! Runs live dungeons: the mobs of a dungeon a player comes near, its boss, the chest the boss
//! leaves, and its portals ([`PortalPlan`]). The run rules are our own until a capture shows a
//! dungeon run.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::data::Dungeons;
use crate::delves::devices::DeviceKind;
use crate::dungeon_reach::DungeonReach;
use crate::dungeons::{DungeonCells, KitClass, PlacedDungeon, Spot};
use crate::events::EntityId;
use crate::geom::BlockPos;
use crate::worlds::Biome;

/// How long after their births a dungeon's mobs are activated (40 ms after `!spawn`'s
/// official births).
pub(crate) const ACTIVATE_AFTER: Duration = Duration::from_millis(40);

/// A cleared dungeon's prop; its prefab is biomes.yaml's
/// ([`crate::data::Data::prop_prefab`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Prop {
    /// The boss's chest, of the dungeon's biome and class.
    Chest(Biome, KitClass),
    /// The boss's chest its kill row names in place of its class's (world_quests.yaml `chest`).
    /// It is the `n`th of biomes.yaml's `props.chests.own`, of the dungeon's biome and class,
    /// which its credit and loot biome are. Seen in the Drowned World: the sea dragon's egg chest
    /// at its Large's end, its stars a Large's.
    OwnChest(Biome, KitClass, u8),
    /// The "Dungeon Exit Portal" (`portal_questcompleted`), on a completion spot (tag 8).
    Completion,
    /// The "Dungeon Complete Portal" (`portal_questoutside`), on an outside spot (tag 11).
    Outside,
    /// A teleporter (`portal_dungeonbasic`), on a teleporter spot (tag 7).
    Teleporter,
    /// A Shadow Tower room's chest.
    ShadowChest,
    /// A quest's chest, which a Shadow Tower room's first Cursed Skulls leave ([`crate::skulls`]).
    QuestChest,
    /// A Shadow Tower room's Cursed Skulls ([`crate::skulls`]).
    Skulls,
    /// A Sky Realm lair's Dark Heart, its prism quest's trigger ([`crate::dark_hearts`]).
    DarkHeart,
    /// A Radiant prism placed by its Dark Heart, which any hit breaks ([`crate::dark_hearts`]).
    Prism,
    /// The vault of a floor's run: the chest of its last room ([`crate::locks`]).
    Vault,
    /// The Everdark Vault, the Shadow Colosseum's chest ([`crate::invasions`]).
    InvasionVault,
    /// The tiny quest offer the Shadow Colosseum's quest leaves beside its vault.
    Offer,
    /// A delve's device: its kind here, its prefab, tier and state on the device store
    /// ([`crate::delves::devices::DelveDevice`]), its prefab not biomes.yaml's.
    Delve(crate::delves::devices::DeviceKind),
}

impl Prop {
    /// Whether it is a chest, which hits break.
    #[must_use]
    pub const fn is_chest(self) -> bool {
        matches!(
            self,
            Self::Chest(..) | Self::OwnChest(..) | Self::ShadowChest | Self::QuestChest
        )
    }

    /// Whether hits break it, at its hits: a chest, or a prism, which breaks at its first.
    #[must_use]
    pub const fn breaks(self) -> bool {
        self.is_chest()
            || matches!(self, Self::Prism)
            || matches!(self, Self::Delve(kind) if kind.breaks())
    }

    /// A delve device's kind; `None` for a dungeon's prop.
    #[must_use]
    pub const fn delve_kind(self) -> Option<DeviceKind> {
        match self {
            Self::Delve(kind) => Some(kind),
            _ => None,
        }
    }

    /// Whether it is a portal, which stays until the world goes ([`PortalPlan`]).
    #[must_use]
    pub const fn is_portal(self) -> bool {
        matches!(self, Self::Completion | Self::Outside | Self::Teleporter)
            || matches!(self, Self::Delve(DeviceKind::Portal))
    }

    /// Whether it is a reward its players take, a chest or a vault, which stays until taken.
    #[must_use]
    pub const fn is_reward(self) -> bool {
        self.is_chest()
            || matches!(self, Self::Vault | Self::InvasionVault)
            || matches!(self, Self::Delve(kind) if kind.is_reward())
    }

    /// Whether a client drops it with its map column, so that it is shown again with the column:
    /// a portal or a reward ([`crate::Instance`]'s columns).
    #[must_use]
    pub const fn goes_with_column(self) -> bool {
        self.is_portal() || self.is_reward()
    }

    /// Whether the Loot key or a hit starts its quest: a Cursed Skulls totem or a Dark Heart.
    #[must_use]
    pub const fn triggers(self) -> bool {
        matches!(
            self,
            Self::Skulls | Self::DarkHeart | Self::Delve(DeviceKind::Trigger2)
        )
    }

    /// The biome of a dungeon's boss chest; `None` for any other prop (a Shadow Tower room's).
    #[must_use]
    pub(crate) const fn chest_biome(self) -> Option<Biome> {
        match self {
            Self::Chest(biome, _) | Self::OwnChest(biome, ..) => Some(biome),
            _ => None,
        }
    }

    /// The row of biomes.yaml's props that places it, for a chest ([`ChestRole`]).
    #[must_use]
    pub(crate) const fn chest_role(self) -> Option<ChestRole> {
        match self {
            Self::Chest(_, KitClass::Recipe) => Some(ChestRole::Recipe),
            Self::Chest(_, KitClass::Large) => Some(ChestRole::Large),
            Self::Chest(..) => Some(ChestRole::Lair),
            Self::OwnChest(biome, class, _) => Self::Chest(biome, class).chest_role(),
            Self::ShadowChest => Some(ChestRole::ShadowChest),
            Self::QuestChest => Some(ChestRole::QuestChest),
            Self::Vault | Self::InvasionVault => Some(ChestRole::Vault),
            Self::Completion
            | Self::Offer
            | Self::Outside
            | Self::Teleporter
            | Self::Skulls
            | Self::DarkHeart
            | Self::Prism
            | Self::Delve(_) => None,
        }
    }
}

/// The row of props in biomes.yaml that placed a chest, `props.chests` or its own, which trvd's
/// rewards of play go by. A lair and a Shadow Tower room's quest place the same prefab, so the
/// prefab cannot tell them apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChestRole {
    /// `props.chests.lair`, also used by crowd lairs, outposts and shrines.
    Lair,
    /// The end of the quest of a large dungeon's room (its lesser boss), whose chest is a lair's
    /// (`crate::kill_quests`). It has no prop row; its quest credits it.
    Room,
    /// `props.chests.large`.
    Large,
    /// `props.chests.recipe`.
    Recipe,
    /// `props.quest_chest`.
    QuestChest,
    /// `props.shadow_chest`.
    ShadowChest,
    /// `props.vault`.
    Vault,
    /// A delve tier's end, at its boss's death (`delves::records`): no chest, but a quest's
    /// rewards.
    DelveTier,
}

/// Where a dungeon starts, a Shadow Tower room's exit and the admin's start: its outside spot
/// (tag 11, `QuestTeleporterOutside`) when it has one, else the cell above its root's plug,
/// its entrance.
#[must_use]
pub fn start_of(dungeon: &PlacedDungeon) -> [f32; 3] {
    let at = dungeon
        .spots()
        .iter()
        .find(|(spot, _)| *spot == Spot::Exit)
        .map_or(
            [dungeon.origin[0], dungeon.origin[1] + 1, dungeon.origin[2]],
            |&(_, at)| at,
        );
    stand(at)
}

/// Returns the position of `dungeon`'s boss: its first boss spot (tag 4), otherwise its first quest
/// spot (tag 3), in placing order. The roster, the world map's record of a lair and the lair sites'
/// gap use it ([`PlacedDungeon::record_spot`]).
#[must_use]
pub fn boss_of(dungeon: &PlacedDungeon) -> Option<[i32; 3]> {
    first_boss(&dungeon.spots()).map(|(_, at)| at)
}

/// The boss's spot among `spots` ([`boss_of`]), and which kind it is.
fn first_boss(spots: &[(Spot, [i32; 3])]) -> Option<(Spot, [i32; 3])> {
    let first = |wanted| spots.iter().find(|(spot, _)| *spot == wanted);
    first(Spot::Boss).or_else(|| first(Spot::Quest)).copied()
}

/// A dungeon's portals, from its layout: where each is placed and where it takes a player
/// ([`crate::dungeons::Spot`]'s tags; the exe's rules).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PortalPlan {
    /// Its teleporters, in their ring's order.
    pub teleporters: Vec<Portal>,
    /// Its quest portals, in their ring's order.
    pub quest: Vec<Portal>,
}

/// One of a dungeon's portals ([`PortalPlan`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Portal {
    /// What it is: [`Prop::Teleporter`], [`Prop::Completion`] or [`Prop::Outside`].
    pub prop: Prop,
    /// Its position.
    pub at: [f32; 3],
    /// Where it takes a player: its next one's place.
    pub to: [f32; 3],
}

impl PortalPlan {
    /// Returns the portals of `dungeon`, whose cells are `cells`: the exe's, plus trvd's where the
    /// exe's leave its boss no exit or its sealed boss room no way in.
    #[must_use]
    pub fn of(dungeon: &PlacedDungeon, cells: &DungeonCells) -> Self {
        if crate::invasions::colosseum_of(dungeon).is_some() {
            return Self::official(dungeon);
        }
        let reach = DungeonReach::of(dungeon, cells);
        Self::official(dungeon).with_ways(dungeon, &reach)
    }

    /// The exe's portals of `dungeon`, from its layout's tags alone.
    #[must_use]
    pub fn official(dungeon: &PlacedDungeon) -> Self {
        let spots = dungeon.spots();
        let of = |wanted: Spot| {
            let spots = spots.iter().filter(move |(spot, _)| *spot == wanted);
            spots.map(|&(_, at)| at)
        };
        let mut ends: Vec<[i32; 3]> = of(Spot::Teleporter).collect();
        if ends.len() < 2 {
            ends.clear();
        }
        shuffle(&mut ends, portal_seed(dungeon));
        let teleporters = ring(ends.into_iter().map(|at| (Prop::Teleporter, at)));
        let completions = of(Spot::Completion).map(|at| (Prop::Completion, at));
        let outside = of(Spot::Exit).map(|at| (Prop::Outside, at));
        Self {
            teleporters,
            quest: ring(completions.chain(outside)),
        }
    }

    /// The plan plus trvd's portals where it leaves the boss of `dungeon`, walked as `reach` says,
    /// no exit or its sealed room no way in.
    fn with_ways(mut self, dungeon: &PlacedDungeon, reach: &DungeonReach) -> Self {
        if reach.boss().is_none() || reach.buried() {
            return self;
        }
        let mut taken: Vec<[i32; 3]> = dungeon.spots().iter().map(|&(_, at)| at).collect();
        if !reach.exits(&self.quest) {
            let mut list: Vec<(Prop, [i32; 3])> = (self.quest.iter())
                .map(|portal| (portal.prop, portal.at.map(|v| v.floor() as i32)))
                .collect();
            let by_boss = |&(_, at): &(Prop, [i32; 3])| reach.from_boss(stand(at));
            if !list.iter().any(by_boss)
                && let Some(at) = reach.stand_by_boss(&taken)
            {
                taken.push(at);
                list.insert(0, (Prop::Completion, at));
            }
            if !list.is_empty()
                && !reach.exits(&ring(list.iter().copied()))
                && let Some(at) = reach.stand_at_entrance(&taken)
            {
                taken.push(at);
                let first = list.iter().position(by_boss);
                list.insert(first.map_or(list.len(), |i| i + 1), (Prop::Outside, at));
            }
            self.quest = ring(list.into_iter());
        }
        if reach.linked(&self.teleporters) == Some(false) && reach.sealed() == Some(true) {
            let entrance = reach.stand_at_entrance(&taken);
            if let Some(entrance) = entrance {
                taken.push(entrance);
            }
            if let (Some(entrance), Some(room)) = (entrance, reach.stand_by_boss(&taken)) {
                let pair = [(Prop::Teleporter, entrance), (Prop::Teleporter, room)];
                self.teleporters.extend(ring(pair.into_iter()));
            }
        }
        self
    }
}

/// `portals` standing on their cells, each leading to the next, the last to the first.
fn ring(portals: impl Iterator<Item = (Prop, [i32; 3])>) -> Vec<Portal> {
    let stood: Vec<(Prop, [f32; 3])> = portals.map(|(prop, at)| (prop, stand(at))).collect();
    let next = |i: usize| stood[(i + 1) % stood.len()].1;
    let portals = stood.iter().enumerate();
    portals
        .map(|(i, &(prop, at))| Portal {
            prop,
            at,
            to: next(i),
        })
        .collect()
}

/// `items` shuffled by the exe's swap rule ([`PortalPlan`]) with the draws of `seed`
/// (splitmix64).
fn shuffle<T>(items: &mut [T], seed: u64) {
    let mut state = seed;
    for i in 1..items.len() {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let j = crate::worldgen::mix(state) % (i as u64 + 1);
        items.swap(i, usize::try_from(j).unwrap_or(0));
    }
}

/// The seed of `dungeon`'s teleporters' shuffle: a hash of its kit's name alone. So every
/// instance of a kit rings its portals in one order. In the Drowned World both rainbowtrees' 4
/// portals ring in the same order of their heights. The hash the official draws is the
/// layout's RNG, not ported.
#[must_use]
pub fn portal_seed(dungeon: &PlacedDungeon) -> u64 {
    crate::worldgen::mix(name_hash(&dungeon.kit.name))
}

/// The FNV-1a hash of `name`.
fn name_hash(name: &str) -> u64 {
    name.bytes().fold(0xCBF2_9CE4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3)
    })
}

/// The contents of a gem world's kits, from the `kits` of its file: who is
/// placed in each kit and what its quest controllers run, each kit by its name
/// ([`crate::dungeons::Kits::named`]: a Large's folder, a lair's archive path).
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KitBook {
    /// The most residents a lair places on its NPC cells (tag 1); a Large fills every one.
    pub lair_residents: usize,
    /// How many room controllers a Large places on its quest cells (tag 3).
    pub rooms: usize,
    /// The share of residents promoted ([`Resident::promoted`]).
    pub promote: f64,
    /// Each kit's row, by its name.
    pub rows: BTreeMap<String, KitRow>,
    /// The summed rows of the Larges that a zone's Large with no row of its own uses, by the zone's
    /// biome ([`KitBook::row`]).
    #[serde(default)]
    pub zones: BTreeMap<Biome, ZoneLarges>,
    #[serde(rename = "src")]
    _src: String,
}

/// A zone's row of a [`KitBook`]'s `zones`.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ZoneLarges {
    /// The Larges, each a kit of a row.
    pub larges: Vec<String>,
    #[serde(rename = "src")]
    _src: String,
}

impl KitBook {
    /// Returns the row that the kit `name` of `class` uses in a zone of `biome`. It's its own, or,
    /// for a Large, the sum of its zone's Larges' rows. The sum is a guess. Every Large has a boss
    /// controller, its rooms and a resident on every NPC cell, with the kit's family its zone's.
    #[must_use]
    pub fn row(&self, name: &str, class: KitClass, biome: Biome) -> Option<Cow<'_, KitRow>> {
        if let Some(row) = self.rows.get(name) {
            return Some(Cow::Borrowed(row));
        }
        if class != KitClass::Large {
            return None;
        }
        let zone = self.zones.get(&biome)?;
        let add = |into: &mut BTreeMap<String, u32>, from: &BTreeMap<String, u32>| {
            for (name, &weight) in from {
                *into.entry(name.clone()).or_default() += weight;
            }
        };
        let mut sum = KitRow::default();
        for row in zone.larges.iter().filter_map(|large| self.rows.get(large)) {
            add(&mut sum.residents, &row.residents);
            add(&mut sum.bosses, &row.bosses);
            add(&mut sum.rooms, &row.rooms);
            for (event, residents) in &row.events {
                add(sum.events.entry(event.clone()).or_default(), residents);
            }
        }
        Some(Cow::Owned(sum))
    }
}

/// A kit's row of a [`KitBook`]: mobs by their prefabs under `npc/`, quests by name, each with
/// its weight.
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KitRow {
    /// Its residents' draw.
    #[serde(default)]
    pub residents: BTreeMap<String, u32>,
    /// A lair's controller's quests, in place of its zone's pool.
    #[serde(default)]
    pub quests: BTreeMap<String, u32>,
    /// A Large's boss quests, one drawn per instance.
    #[serde(default)]
    pub bosses: BTreeMap<String, u32>,
    /// A Large's room quests, one drawn per room.
    #[serde(default)]
    pub rooms: BTreeMap<String, u32>,
    /// The residents an event adds to the draw in a world made during it
    /// ([`crate::worlds::Recipe::made_during`]), by event.
    #[serde(default)]
    pub events: BTreeMap<String, BTreeMap<String, u32>>,
    #[serde(rename = "src")]
    _src: String,
}

/// What a gem world's kit places at its waking ([`KitBook`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KitPlan {
    /// The controller of its boss: a lair's or a Large's.
    pub boss: Option<Controller>,
    /// A Large's room controllers.
    pub rooms: Vec<Controller>,
    pub residents: Vec<Resident>,
}

/// A quest controller of a [`KitPlan`]: its cell and its quest (`None` for its biome's draw).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Controller {
    /// Its cell.
    pub at: [i32; 3],
    /// Its quest's name.
    pub quest: Option<String>,
}

/// A resident of a [`KitPlan`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resident {
    /// Its cell; it is placed at the integer corner.
    pub at: [i32; 3],
    /// Its prefab under `npc/`, `None` for its biome's draw.
    pub prefab: Option<String>,
    /// Whether it's promoted: born a world boss, tagged as one, `dungeon` too in a Large.
    /// About 1 in 35 residents is, each assumed to be its own draw.
    pub promoted: bool,
}

/// The salts of a kit plan's draws.
const KIT_QUEST_DRAW: u64 = 0x9_0e57;
const KIT_ROOM_DRAW: u64 = 0x9003;
const KIT_RESIDENT_DRAW: u64 = 0x2e5_1de;
const KIT_PROMOTE_DRAW: u64 = 0x9_207e;
const KIT_CELLS_DRAW: u64 = 0xce_115;

impl KitPlan {
    /// Returns the plan of `dungeon` by `book` in a zone of `biome` whose quest pool is `pool`, in
    /// a world made during the events `live`, where `runs` says which quests trvd runs. `None` for
    /// a Large with no row, of its own or its zone's ([`KitBook::row`]).
    #[must_use]
    pub fn of(
        dungeon: &PlacedDungeon,
        book: &KitBook,
        (biome, pool): (Biome, Option<&BTreeMap<String, u32>>),
        live: &[&str],
        runs: &dyn Fn(&str) -> bool,
    ) -> Option<Self> {
        let row = book.row(&dungeon.kit.name, dungeon.class, biome);
        let row = row.as_deref();
        let large = dungeon.class == KitClass::Large;
        let spots = dungeon.spots();
        let of = |wanted: Spot| -> Vec<[i32; 3]> {
            let cells = spots.iter().filter(|(spot, _)| *spot == wanted);
            cells.map(|&(_, at)| at).collect()
        };
        let (npcs, quests, bosses) = (of(Spot::Enemy), of(Spot::Quest), of(Spot::Boss));
        let empty = BTreeMap::new();
        let ran = |weights: &'_ BTreeMap<String, u32>| {
            let ran = weights.iter().filter(|(quest, _)| runs(quest));
            ran.map(|(quest, &weight)| (quest.clone(), weight))
                .collect::<Vec<_>>()
        };
        let draw = |weights: &[(String, u32)], at: [i32; 3], salt| {
            pick(weights, crate::instance::spot_draw(at, salt)).map(str::to_owned)
        };
        let seed = |salt: u64| {
            let [x, y, z] = dungeon.origin.map(|v| u64::from(v.cast_unsigned()));
            crate::worldgen::mix(salt ^ crate::worldgen::mix(x ^ mix_in(y, z)))
        };
        let mut plan = Self::default();
        let mut npcs = npcs;
        if large {
            let row = row?;
            let bosses_drawn = ran(&row.bosses);
            plan.boss = (bosses.first()).map(|&at| Controller {
                at,
                quest: draw(&bosses_drawn, at, KIT_QUEST_DRAW),
            });
            let mut cells = quests;
            shuffle(&mut cells, seed(KIT_CELLS_DRAW));
            cells.truncate(book.rooms);
            let rooms = ran(&row.rooms);
            plan.rooms = (cells.into_iter())
                .map(|at| Controller {
                    at,
                    quest: draw(&rooms, at, KIT_ROOM_DRAW),
                })
                .collect();
        } else {
            let own = ran(row.map_or(&empty, |row| &row.quests));
            let own = if own.is_empty() {
                ran(pool.unwrap_or(&empty))
            } else {
                own
            };
            plan.boss = (quests.first().or(bosses.first())).map(|&at| Controller {
                at,
                quest: draw(&own, at, KIT_QUEST_DRAW),
            });
            shuffle(&mut npcs, seed(KIT_RESIDENT_DRAW));
            npcs.truncate(book.lair_residents);
        }
        let mut weights: BTreeMap<&str, u32> = BTreeMap::new();
        if let Some(row) = row {
            let events = live.iter().filter_map(|event| row.events.get(*event));
            for (prefab, &weight) in row.residents.iter().chain(events.flatten()) {
                *weights.entry(prefab.as_str()).or_default() += weight;
            }
        }
        let weights: Vec<(String, u32)> = (weights.into_iter())
            .map(|(prefab, weight)| (prefab.to_owned(), weight))
            .collect();
        plan.residents = (npcs.into_iter())
            .map(|at| Resident {
                at,
                prefab: draw(&weights, at, KIT_RESIDENT_DRAW),
                promoted: crate::instance::spot_draw(at, KIT_PROMOTE_DRAW) < book.promote,
            })
            .collect();
        Some(plan)
    }

    /// The plan of `dungeon`, standing in a zone of `biome` on `ground`, where its world is a gem
    /// world whose file has `kits`.
    #[must_use]
    pub fn of_ground(
        ground: &crate::AdventureGround,
        dungeon: &PlacedDungeon,
        biome: Biome,
    ) -> Option<Self> {
        let (book, live) = kit_book(ground.recipe())?;
        let quests = crate::world_quests::WorldQuests::builtin();
        let runs = |quest: &str| quests.runs(quest, &live);
        let zone = (biome, quests.pools.get(&biome));
        Self::of(dungeon, book, zone, &live, &runs)
    }

    /// The controller at the cell `at`, its boss's or a room's.
    #[must_use]
    pub fn controller(&self, at: [i32; 3]) -> Option<&Controller> {
        let mut all = self.boss.iter().chain(&self.rooms);
        all.find(|controller| controller.at == at)
    }
}

/// `y` and `z` mixed into one word for a seed.
fn mix_in(y: u64, z: u64) -> u64 {
    crate::worldgen::mix(y ^ crate::worldgen::mix(z))
}

/// The name of `weights` a draw of `unit` (0 to below 1) takes, each by its weight; `None` for no
/// weight.
fn pick(weights: &[(String, u32)], unit: f64) -> Option<&str> {
    let total: u64 = weights.iter().map(|&(_, weight)| u64::from(weight)).sum();
    let mut left = (unit * total as f64) as u64;
    for (name, weight) in weights {
        if left < u64::from(*weight) {
            return Some(name);
        }
        left -= u64::from(*weight);
    }
    None
}

/// Returns the kits' book of the gem world of `recipe`, and the events it was made during: the
/// events whose list a zone of the recipe holds in place of its own
/// ([`crate::worlds::Recipe::made_during`]).
#[must_use]
pub fn kit_book(recipe: &crate::worlds::Recipe) -> Option<(&'static KitBook, Vec<&'static str>)> {
    let crate::worlds::Realm::Adventure2(key) = recipe.realm else {
        return None;
    };
    let file = key.file();
    let book = file.kits.as_ref()?;
    let mut live: Vec<&'static str> = Vec::new();
    for (zone, events) in recipe.zones.iter().zip(&file.zone_events) {
        let chosen = events.iter().filter(|(_, list)| list == zone.dungeon_list);
        live.extend(chosen.map(|(event, _)| event.as_str()));
    }
    live.sort_unstable();
    live.dedup();
    Some((book, live))
}

/// Where a quest's end stamps its ground's marker over its dungeon ([`end_marks`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkAt {
    /// On top of its cells, centred on them in x and z, its base a cell above the highest.
    /// The Radiant Ruins: both ends centred on the quest's box, the base on its top. That
    /// box (0xC0 f9) is assumed to be its cells'.
    Top,
    /// On its quest box, the union of its pieces' boxes ([`PlacedDungeon::union_box`], 0xC0 f9),
    /// centred on the floor of the box's centre in x and z ([`PlacedDungeon::box_centre`]), its
    /// base at the box's top, f1.y.
    QuestBox,
}

/// Where the quest end of a Large of a world of `realm` stamps its ground's marker
/// ([`end_marks`]): an adventure2 world's file's `end_mark`; `None` elsewhere.
#[must_use]
pub fn large_end_mark(realm: crate::worlds::Realm) -> Option<MarkAt> {
    match realm {
        crate::worlds::Realm::Adventure2(key) => key.file().end_mark,
        _ => None,
    }
}

/// Returns what the end of `dungeon`'s quest stamps over it, for a Sky Realm lair
/// ([`crate::Registry::end_dungeon_quest`]) or for a Large where [`large_end_mark`] says so (its
/// quest portals are its [`PortalPlan`]'s).
#[must_use]
pub fn end_marks(
    dungeon: &PlacedDungeon,
    marker: Option<&libretrv_content::blueprint::Blueprint>,
    at: MarkAt,
    catalog: &crate::block::BlockCatalog,
) -> Vec<crate::events::BlockChange> {
    let Some(marker) = marker else {
        return Vec::new();
    };
    let anchor = match at {
        MarkAt::Top => {
            let (low, high) = dungeon.bounds();
            let centre = |axis: usize| (low[axis] + high[axis]).div_euclid(2);
            [centre(0), high[1] + 1, centre(2)]
        }
        MarkAt::QuestBox => {
            let [x, _, z] = dungeon.box_centre();
            [x, dungeon.union_box().1[1], z]
        }
    };
    let mut cells = Vec::new();
    for voxel in &marker.voxels {
        let material = crate::block::voxel_material(voxel);
        let Some(nearest) = catalog.nearest(material) else {
            continue;
        };
        let [x, y, z] = std::array::from_fn(|axis| anchor[axis] + voxel.pos[axis]);
        if (0..256).contains(&y) {
            cells.push(crate::events::BlockChange {
                pos: BlockPos::new(x, y, z),
                block: crate::block::Block::Palette(nearest.id),
            });
        }
    }
    cells
}

impl crate::instance::Instance {
    /// The end of the quest of the cleared Large at `origin`, marked over it where its world's file
    /// says ([`large_end_mark`]). Seen in a Drowned World capture: the red X 1 ms after the end
    /// frame, so in the same tick. Nothing for another dungeon or world.
    pub(crate) fn mark_large_end(&mut self, origin: [i32; 3]) -> Vec<crate::events::Outgoing> {
        let Some(run) = self.runs.runs.get(&origin) else {
            return Vec::new();
        };
        if run.room.is_some() || run.dungeon.class != KitClass::Large {
            return Vec::new();
        }
        let realm = self.adventure_ground().map(|ground| ground.recipe().realm);
        let Some(at) = realm.and_then(large_end_mark) else {
            return Vec::new();
        };
        let dungeon = Arc::clone(&run.dungeon);
        self.stamp_end_mark(&dungeon, at)
    }

    /// The quest marker of its ground stamped over `dungeon` where `at` says, as one change, kept
    /// in the world's edits, which every player present learns of ([`end_marks`]).
    pub(crate) fn stamp_end_mark(
        &mut self,
        dungeon: &PlacedDungeon,
        at: MarkAt,
    ) -> Vec<crate::events::Outgoing> {
        let ground = self.adventure_ground();
        let marker = ground.as_ref().and_then(|ground| ground.quest_marker());
        let cells = end_marks(dungeon, marker, at, &self.content().blocks);
        let check = self.check_stamp(&cells);
        let marked = check.changes();
        tracing::debug!(world = %self.id(), kit = %dungeon.kit.name, marked, "a quest's end marked its dungeon");
        self.apply_stamp(check).1
    }
}

/// The positions of a dungeon's mobs: its boss, its elites and its enemies, as spots of the world
/// ([`PlacedDungeon::spots`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Roster {
    /// The boss's spot, if it has one.
    pub boss: Option<[i32; 3]>,
    /// The elites' spots.
    pub elites: Vec<[i32; 3]>,
    /// The enemies' spots, spread over its enemy spots.
    pub enemies: Vec<[i32; 3]>,
}

impl Roster {
    /// The roster of `dungeon` within the caps of `dungeons`.
    #[must_use]
    pub fn of(dungeon: &PlacedDungeon, dungeons: &Dungeons) -> Self {
        let spots = dungeon.spots();
        let of = |spot: Spot| -> Vec<[i32; 3]> {
            spots
                .iter()
                .filter(|(s, _)| *s == spot)
                .map(|&(_, at)| at)
                .collect()
        };
        let boss = first_boss(&spots);
        let mut quests = of(Spot::Quest);
        // A boss at a quest spot takes the first one, and the elites the others.
        if matches!(boss, Some((Spot::Quest, _))) {
            quests.remove(0);
        }
        quests.truncate(dungeons.elites);
        let all = of(Spot::Enemy);
        // Spread over the dungeon's spots in their order.
        let n = all.len().min(dungeons.enemies);
        let enemies = (0..n).map(|i| all[i * all.len() / n]).collect();
        Self {
            boss: boss.map(|(_, at)| at),
            elites: quests,
            enemies,
        }
    }
}

/// A woken dungeon.
#[derive(Debug, Clone)]
pub(crate) struct Run {
    pub(crate) dungeon: Arc<PlacedDungeon>,
    /// The chest its clear leaves.
    pub(crate) chest: Prop,
    /// A run's room: its pad ([`crate::pads::Pads::runs`]).
    pub(crate) room: Option<usize>,
    /// Its boss while it lives.
    pub(crate) boss: Option<EntityId>,
    /// Its mobs, the boss and its waves' among them.
    pub(crate) mobs: Vec<EntityId>,
    /// Its placed totems: a run's room's, or an adventure dungeon's skull spots'
    /// ([`crate::skulls`]).
    pub(crate) totems: Vec<crate::skulls::Totem>,
    /// A run's room's totems gone whose quests ended, the quests kept.
    pub(crate) ended_quests: Vec<crate::skulls::Totem>,
    /// A mob-less lair's Dark Heart ([`crate::dark_hearts`]).
    pub(crate) heart: Option<crate::dark_hearts::Heart>,
    /// The positions of its trap cells ([`crate::dungeons::DungeonCells::traps`]).
    pub(crate) traps: Vec<BlockPos>,
    /// Its parts whose gates are still up ([`crate::traps`]).
    pub(crate) gates: Vec<Gated>,
    /// An adventure dungeon's elites, by their quest spots.
    pub(crate) elites: Vec<([i32; 3], EntityId)>,
    /// When each of its shooting and falling traps looks next ([`crate::traps`]).
    pub(crate) shots: BTreeMap<BlockPos, Instant>,
    /// Since when no player has been near it.
    pub(crate) quiet_since: Option<Instant>,
}

/// A part of a dungeon whose gates are up ([`crate::traps::gated`]): their cells, and the quest
/// spots whose quests open them once all have ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gated {
    /// The gate cells.
    pub cells: Vec<BlockPos>,
    /// The quest spots (tag 3) whose quests open them; none, and they open only at the clear.
    pub quests: Vec<[i32; 3]>,
}

/// A dungeon's prop, its prop store entry (`entities.rs`): what it is, its run and where a
/// portal takes a player. Its place and a chest's vitals are on the stores.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RunProp {
    pub(crate) prop: Prop,
    /// Its run: a dungeon's, keyed by the cell of its root's plug ([`Runs`]), or a delve device's,
    /// by its tier ([`RunKey`]).
    pub(crate) run: RunKey,
    /// Where a portal takes a player: its next portal's place ([`PortalPlan`]), or a run room's
    /// exit, which in a quiet part is its arrival. `None` for any other prop.
    pub(crate) partner: Option<[f32; 3]>,
}

/// What a prop belongs to: a dungeon's run, by the cell of its root's plug, or a
/// delve's tier, its region n = floor(x / 832). Dungeons sort before delve tiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RunKey {
    /// A dungeon's run (`Runs`).
    Dungeon([i32; 3]),
    /// A delve's tier n.
    Delve {
        /// The tier, from 0 at the run's start.
        tier: u32,
    },
}

impl RunKey {
    /// The dungeon's root's plug cell; `None` for a delve tier.
    #[must_use]
    pub const fn dungeon(self) -> Option<[i32; 3]> {
        match self {
            Self::Dungeon(origin) => Some(origin),
            Self::Delve { .. } => None,
        }
    }
}

/// The woken dungeons of a world, by the cell of their root's plug, and those cleared.
#[derive(Debug, Default)]
pub(crate) struct Runs {
    pub(crate) runs: BTreeMap<[i32; 3], Run>,
    pub(crate) cleared: BTreeSet<[i32; 3]>,
    /// The adventure dungeons' bosses' quests, by the cell of their root's plug, each dungeon's
    /// boss's first, standing until the world goes ([`crate::kill_quests`]).
    pub(crate) quests: BTreeMap<[i32; 3], Vec<crate::kill_quests::Kill>>,
    /// The dungeons past the map's first rings that players came near, with their hexes, in the
    /// order found. The world map lists them after its own ([`crate::Instance::found_dungeons`]).
    pub(crate) found: Vec<(
        crate::zones::Hex,
        std::sync::Arc<crate::dungeons::PlacedDungeon>,
    )>,
    /// The dungeons whose teleporters are placed ([`PortalPlan`]), keyed by the cell of their
    /// root's plug.
    pub(crate) teleporters: BTreeSet<[i32; 3]>,
    /// The spots whose quests ended: a totem's, at its last wave's end ([`crate::skulls`]), or in
    /// an adventure world an elite's, once it is gone ([`crate::traps`]).
    pub(crate) ended: BTreeSet<[i32; 3]>,
    pub(crate) next_check: Option<Instant>,
    /// The activations due of the mobs woken: when, and whether each was born fighting
    /// ([`crate::WorldEvent::MobActivated`]).
    pub(crate) activations: Vec<(Instant, EntityId, bool)>,
    /// The mobs that died and went since the dungeons were last looked at, and where.
    pub(crate) fallen: Vec<(EntityId, [f32; 3])>,
    /// The chests broken and when they go, and where they stood.
    pub(crate) broken: Vec<(Instant, EntityId, [f32; 3])>,
    /// The traps' clock's start, the first tick's ([`crate::traps`]).
    pub(crate) epoch: Option<Instant>,
    /// The vanishing cells a player touched, and when each goes ([`crate::traps`]).
    pub(crate) vanishing: BTreeMap<BlockPos, Instant>,
    /// The next portals of the rooms cleared, closed, and what they open to
    /// ([`crate::Registry::open_next_portals`]).
    pub(crate) opened: Vec<(crate::objects::ObjectSpec, String)>,
    /// The objects of the woken dungeons without mobs (their stations), to be placed where no
    /// object is ([`crate::Registry::place_standing_objects`]).
    pub(crate) standing: Vec<crate::objects::ObjectSpec>,
    /// The vaults standing, by entity, and their locks ([`crate::locks`]).
    pub(crate) vaults: BTreeMap<EntityId, crate::locks::Vault>,
    /// The waves' loot due ([`crate::skulls`]).
    pub(crate) wave_loot: Vec<crate::skulls::WaveLoot>,
    /// When a run's first totem first started, which starts the run's clock
    /// ([`crate::WorldEvent::FloorCleared`], [`crate::skulls`]).
    pub(crate) started: Option<Instant>,
    /// A Pinnacle's dead taken to be raised, and when ([`crate::skulls`]).
    pub(crate) raising: Vec<(Instant, crate::events::SessionId)>,
}

/// Returns the centre of the block cell `at`, on its floor: where a mob or prop of a spot is
/// placed.
#[must_use]
pub fn stand(at: [i32; 3]) -> [f32; 3] {
    [at[0] as f32 + 0.5, at[1] as f32, at[2] as f32 + 0.5]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dungeons::{Layout, Placed, PlacedDungeon};
    use libretrv_content::blueprint::BoundingBox;
    use libretrv_content::dungeon::{Joint, Kit, KitKind, KitPiece, PieceShape};
    use std::path::PathBuf;

    fn dungeon(tags: &[(u8, [i32; 3])]) -> PlacedDungeon {
        kit_dungeon("k", tags, [100, 70, -50])
    }

    /// One piece of a kit named `name` holding `tags`, its root's plug at `origin`.
    fn kit_dungeon(name: &str, tags: &[(u8, [i32; 3])], origin: [i32; 3]) -> PlacedDungeon {
        let shape = PieceShape {
            name: "room".into(),
            path: PathBuf::from("room"),
            plug: Joint {
                number: 0,
                turns: 0,
                pos: [0, 0, 0],
            },
            sockets: Vec::new(),
            tags: tags
                .iter()
                .map(|&(number, pos)| Joint {
                    number,
                    turns: 0,
                    pos,
                })
                .collect(),
            bounds: BoundingBox {
                min: [-20, 0, -20],
                max: [20, 10, 20],
            },
            collisions: Vec::new(),
            cells: 0,
        };
        let kit = Kit {
            name: name.into(),
            kind: KitKind::Dungeon,
            pieces: vec![KitPiece {
                shape: Arc::new(shape),
                quantity: 1,
                weight: 1.0,
            }],
            bounds: None,
            skipped: Vec::new(),
            folder: String::new(),
            captured: false,
        };
        let layout = Layout {
            placed: vec![Placed {
                piece: 0,
                turns: 0,
                offset: [0, 0, 0],
            }],
            queries: 1,
        };
        PlacedDungeon::new(Arc::new(kit), layout, origin)
    }

    fn caps() -> &'static Dungeons {
        &crate::data::Data::builtin().tuning().dungeons
    }

    #[test]
    fn roster_takes_boss_and_elites() {
        let mut tags = vec![
            (4, [0, 1, 0]),
            (3, [1, 1, 0]),
            (3, [2, 1, 0]),
            (3, [3, 1, 0]),
            (8, [5, 1, 0]),
        ];
        tags.extend((0..20).map(|i| (1, [i - 10, 1, 7])));
        let roster = Roster::of(&dungeon(&tags), caps());
        assert_eq!(roster.boss, Some([100, 71, -50]));
        assert_eq!(roster.elites, [[101, 71, -50], [102, 71, -50]]);
        assert_eq!(roster.enemies.len(), caps().enemies);
        assert_eq!(roster.enemies[0], [90, 71, -43]);
        assert_eq!(roster.enemies[1], [93, 71, -43]);
        // A lair's boss is its first quest spot.
        let roster = Roster::of(
            &dungeon(&[(3, [1, 1, 1]), (3, [2, 1, 1]), (1, [0, 1, 4])]),
            caps(),
        );
        assert_eq!(roster.boss, Some([101, 71, -49]));
        assert_eq!(roster.elites, [[102, 71, -49]]);
        assert_eq!(roster.enemies, [[100, 71, -46]]);
        // None: no boss.
        assert_eq!(Roster::of(&dungeon(&[(1, [0, 1, 0])]), caps()).boss, None);
        // The tags of the Dreadnought's arena: one stationary target, on the boss spot's column at
        // its own height.
        let arena = dungeon(&[(63, [0, 0, 1]), (4, [0, 2, 0]), (63, [0, 3, 0])]);
        assert_eq!(arena.stationary_targets(), [[100.5, 73.0, -49.5]]);
    }

    /// The places met following `portals` from the first back to it (more than all of them when
    /// it never comes back).
    fn cycle(portals: &[Portal]) -> Vec<[f32; 3]> {
        let mut at: Vec<[f32; 3]> = portals.iter().take(1).map(|portal| portal.at).collect();
        while let Some(next) = portals.iter().find(|p| Some(&p.at) == at.last()) {
            if next.to == at[0] || at.len() > portals.len() {
                break;
            }
            at.push(next.to);
        }
        at
    }

    #[test]
    fn teleporters_ring_every_end() {
        let ends = |n: i32| (0..n).map(|i| (7, [i, 1 + i, 2 * i])).collect::<Vec<_>>();
        for n in [2, 3, 5] {
            let placed = dungeon(&ends(n));
            let plan = PortalPlan::official(&placed);
            assert_eq!(plan.teleporters.len(), n as usize);
            // One cycle over all of them, each on its cell's centre.
            assert_eq!(cycle(&plan.teleporters).len(), n as usize, "{plan:?}");
            let cells: Vec<[f32; 3]> = ends(n)
                .iter()
                .map(|&(_, [x, y, z])| stand([100 + x, 70 + y, z - 50]))
                .collect();
            assert!(plan.teleporters.iter().all(|p| cells.contains(&p.at)));
            assert!(plan.teleporters.iter().all(|p| p.prop == Prop::Teleporter));
            // The same dungeon, the same ring.
            assert_eq!(PortalPlan::official(&placed), plan);
            assert!(plan.quest.is_empty());
        }
        let two = PortalPlan::official(&dungeon(&ends(2))).teleporters;
        assert_eq!((two[0].to, two[1].to), (two[1].at, two[0].at));
        assert_eq!(
            PortalPlan::official(&dungeon(&ends(1))),
            PortalPlan::default()
        );

        // Tag 8 then tag 11, in placing order whatever the tags' order.
        let (a, b, c) = ([1, 1, 1], [2, 1, 2], [3, 1, 3]);
        let quest = |tags: &[(u8, [i32; 3])]| {
            let portals = PortalPlan::official(&dungeon(tags)).quest;
            portals
                .iter()
                .map(|p| (p.prop, p.at, p.to))
                .collect::<Vec<_>>()
        };
        let at = |[x, y, z]: [i32; 3]| stand([100 + x, 70 + y, z - 50]);
        let (done, out) = (Prop::Completion, Prop::Outside);
        assert_eq!(
            quest(&[(11, b), (8, a)]),
            [(done, at(a), at(b)), (out, at(b), at(a))]
        );
        assert_eq!(
            quest(&[(8, a), (11, b), (11, c)]),
            [
                (done, at(a), at(b)),
                (out, at(b), at(c)),
                (out, at(c), at(a))
            ]
        );
        assert_eq!(
            quest(&[(8, a), (8, b)]),
            [(done, at(a), at(b)), (done, at(b), at(a))]
        );
        assert_eq!(quest(&[(8, a)]), [(done, at(a), at(a))]);
        assert_eq!(quest(&[(4, a), (1, b)]), []);
    }

    /// The Drowned World's kits' book.
    fn book() -> &'static KitBook {
        let file = crate::worlds::adventure2::WorldKey::of("drowned")
            .unwrap()
            .file();
        file.kits.as_ref().unwrap()
    }

    /// The plan of the kit `name` of `class` holding `tags` at `origin` in the highlands, in a
    /// world made during the events `live`, with the quests trvd runs there.
    fn plan_of(
        name: &str,
        class: KitClass,
        tags: &[(u8, [i32; 3])],
        origin: [i32; 3],
        live: &[&str],
    ) -> Option<KitPlan> {
        let placed = kit_dungeon(name, tags, origin).with_class(class);
        plan_in(&placed, Biome::FloodHighlands, live)
    }

    /// The plan of `placed` in a zone of `biome` ([`plan_of`]).
    fn plan_in(placed: &PlacedDungeon, biome: Biome, live: &[&str]) -> Option<KitPlan> {
        let quests = crate::world_quests::WorldQuests::builtin();
        let zone = (biome, quests.pools.get(&biome));
        KitPlan::of(placed, book(), zone, live, &|quest| {
            quests.runs(quest, live)
        })
    }

    /// `n` NPC cells (tag 1) in a row, and the cells `extra`.
    fn npc_cells(n: i32, extra: &[(u8, [i32; 3])]) -> Vec<(u8, [i32; 3])> {
        let npcs = (0..n).map(|i| (1, [i % 20 - 10, 1, i / 20 - 5]));
        npcs.chain(extra.iter().copied()).collect()
    }

    /// An official lair places min(5, tag-1) residents from its kit's pool, each on an NPC
    /// cell's integer corner. It places one controller on its quest cell (tag 3) running one
    /// of its kit's quests. A lair of 3 NPC cells places 3.
    #[test]
    fn gem_lair_controller_on_quest() {
        let extra = [(4, [0, 1, 9]), (3, [2, 1, 8])];
        let beehive = "lair/highlands/beehive";
        let plan = plan_of(
            beehive,
            KitClass::Lair,
            &npc_cells(11, &extra),
            [64, 101, 0],
            &[],
        );
        let plan = plan.unwrap();
        let controller = plan.boss.as_ref().unwrap();
        assert_eq!(controller.at, [66, 102, 8]);
        let quest = controller.quest.as_deref().unwrap();
        assert!(
            ["quest_kill_beetle_golden", "quest_kill_caterpillar"].contains(&quest),
            "{quest}"
        );
        assert!(plan.rooms.is_empty());
        assert_eq!(plan.residents.len(), 5);
        let cells: Vec<[i32; 3]> = (0..11).map(|i| [64 + i - 10, 102, -5]).collect();
        let mut at: Vec<[i32; 3]> = plan.residents.iter().map(|r| r.at).collect();
        at.dedup();
        assert_eq!(at.len(), 5);
        assert!(at.iter().all(|at| cells.contains(at)), "{at:?}");
        let pool = ["bee", "bee_firefly", "shadow_knight"];
        let prefab = |resident: &Resident| resident.prefab.clone().unwrap();
        assert!(
            plan.residents
                .iter()
                .all(|r| pool.contains(&prefab(r).as_str()))
        );
        let few = plan_of(
            beehive,
            KitClass::Lair,
            &npc_cells(3, &extra),
            [64, 101, 0],
            &[],
        );
        assert_eq!(few.unwrap().residents.len(), 3);
        // A lair whose kit runs swarms draws one of its own; an unseen kit draws from its zone's
        // pool and its biome's mobs.
        let helmet = plan_of(
            "lair/highlands/helmet",
            KitClass::Lair,
            &extra,
            [0, 101, 0],
            &[],
        );
        let quest = helmet.unwrap().boss.unwrap().quest.unwrap();
        let row = &book().rows["lair/highlands/helmet"];
        assert!(row.quests.contains_key(&quest), "{quest}");
        let quests = crate::world_quests::WorldQuests::builtin();
        assert!(quests.swarm_named(&quest).is_some(), "{quest}");
        let unseen = plan_of(
            "lair/highlands/unseen",
            KitClass::Lair,
            &npc_cells(2, &extra),
            [0; 3],
            &[],
        )
        .unwrap();
        let quest = unseen.boss.unwrap().quest.unwrap();
        assert!(quests.pools[&Biome::FloodHighlands].contains_key(&quest));
        assert!(unseen.residents.iter().all(|r| r.prefab.is_none()));
    }

    /// The tags of rainbowtree's test Large: 30 NPC cells, 3 quest cells and a boss cell.
    fn large_tags() -> Vec<(u8, [i32; 3])> {
        let extra = [
            (3, [5, 1, 5]),
            (3, [-5, 1, 5]),
            (3, [5, 1, -5]),
            (4, [0, 2, 0]),
        ];
        npc_cells(30, &extra)
    }

    /// In the official worlds a Large fills every NPC cell from its kit's pool. Its boss
    /// controller on its boss cell (tag 4) runs its kit's boss quest. Two room controllers
    /// run its room roster's on two of its quest cells. Every rainbowtree instance draws
    /// both the king and the queen, each with its minions.
    #[test]
    fn gem_large_fills_npc_cells() {
        let quests = crate::world_quests::WorldQuests::builtin();
        let data = crate::data::Data::builtin();
        let mut drawn = BTreeMap::new();
        for n in 0..40 {
            let origin = [128 * n, 101, -64 * n];
            let plan = plan_of("rainbowtree", KitClass::Large, &large_tags(), origin, &[]).unwrap();
            assert_eq!(plan.residents.len(), 30);
            let mut cells: Vec<[i32; 3]> = plan.residents.iter().map(|r| r.at).collect();
            cells.sort_unstable();
            cells.dedup();
            assert_eq!(cells.len(), 30);
            let pool = [
                "crab_coralshell",
                "bee_firefly",
                "bat_shearwing",
                "shadow_knight",
            ];
            assert!(
                plan.residents
                    .iter()
                    .all(|r| pool.contains(&r.prefab.as_deref().unwrap()))
            );
            let boss = plan.boss.unwrap();
            assert_eq!(boss.at, [origin[0], 103, origin[2]]);
            let quest = boss.quest.unwrap();
            let kill = quests.kill_named(&quest, &[]).unwrap();
            assert!(
                data.by_prefab(&format!("npc/{}", kill.boss)).is_some(),
                "{quest}"
            );
            for add in kill.adds() {
                assert!(data.by_prefab(&add).is_some(), "{add}");
            }
            drawn.insert(quest, kill.adds());
            assert_eq!(plan.rooms.len(), 2);
            assert_ne!(plan.rooms[0].at, plan.rooms[1].at);
            let rooms = &book().rows["rainbowtree"].rooms;
            for room in &plan.rooms {
                assert_eq!(room.at[1], 102);
                assert!(rooms.contains_key(room.quest.as_deref().unwrap()));
            }
        }
        let npc = |mobs: &[&str]| {
            mobs.iter()
                .map(|mob| format!("npc/{mob}"))
                .collect::<Vec<_>>()
        };
        let king = npc(&["fae_wildfae_fwarrior", "fae_wildfae_fwarrior"]);
        let queen = npc(&["fae_wildfae_mrogue", "fae_wildfae_mwarrior"]);
        let expected = BTreeMap::from([
            ("quest_kill_wildfae_king_dungeon".to_owned(), king),
            ("quest_kill_wildfae_queen_dungeon".to_owned(), queen),
        ]);
        assert_eq!(drawn, expected);
    }

    /// Every official Large has a boss controller, two rooms with quests and a resident on every
    /// NPC cell. None has a biome's mini boss.
    #[test]
    fn drowned_large_stands_boss() {
        use crate::worlds::official::KitList;
        let file = crate::worlds::adventure2::WorldKey::of("drowned")
            .unwrap()
            .file();
        let quests = crate::world_quests::WorldQuests::builtin();
        let mut unseen = BTreeSet::new();
        for ((zone, _, _), events) in file.zones.iter().zip(&file.zone_events) {
            let events = events
                .iter()
                .map(|(event, list)| (Some(event.as_str()), list));
            for (event, list) in [(None, &zone.dungeon_list)].into_iter().chain(events) {
                let Some(KitList::Large(kits)) = KitList::of(Some(&file.lists), list) else {
                    continue;
                };
                let live: Vec<&str> = event.into_iter().collect();
                for (kit, _) in kits {
                    let placed =
                        kit_dungeon(&kit, &large_tags(), [0, 101, 0]).with_class(KitClass::Large);
                    let plan = plan_in(&placed, zone.biome, &live);
                    let plan = plan.unwrap_or_else(|| panic!("{kit}: no plan"));
                    let row = book().row(&kit, KitClass::Large, zone.biome).unwrap();
                    if !book().rows.contains_key(&kit) {
                        unseen.insert(kit.clone());
                    }
                    let controllers = plan.boss.iter().chain(&plan.rooms);
                    assert_eq!(controllers.clone().count(), 3, "{kit}");
                    for controller in controllers {
                        let quest = controller.quest.as_deref();
                        let quest = quest.unwrap_or_else(|| panic!("{kit}: {controller:?}"));
                        assert!(quests.runs(quest, &live), "{kit}: {quest}");
                        assert!(row.bosses.contains_key(quest) || row.rooms.contains_key(quest));
                    }
                    let named = |prefab: &str| {
                        let mut events = row.events.values();
                        row.residents.contains_key(prefab)
                            || events.any(|added| added.contains_key(prefab))
                    };
                    assert_eq!(plan.residents.len(), 30, "{kit}");
                    for resident in &plan.residents {
                        let prefab = resident
                            .prefab
                            .as_deref()
                            .unwrap_or_else(|| panic!("{kit}"));
                        assert!(named(prefab), "{kit}: {prefab}");
                    }
                }
            }
        }
        let unseen: Vec<&str> = unseen.iter().map(String::as_str).collect();
        let want = [
            "domeofcreation",
            "hauntedmansion2",
            "kingtomb2",
            "medievalcastle",
            "thorvianmound",
            "ziggurat",
        ];
        assert_eq!(unseen, want);
        let zones = book().zones.values().flat_map(|zone| &zone.larges);
        assert!(zones.clone().all(|large| book().rows.contains_key(large)));
        let ocean = kit_dungeon("unseen", &large_tags(), [0; 3]).with_class(KitClass::Large);
        assert_eq!(plan_in(&ocean, Biome::FloodOcean, &[]), None);
    }

    /// An official isle Large places krampus_angry only in a world made during Snowfest, in about
    /// 40 % of piratecove's. Across Larges, 2.5-3.5 % of residents are promoted.
    #[test]
    fn snowfest_adds_krampus() {
        let krampus = |live: &[&str]| {
            let (mut krampus, mut all, mut promoted) = (0, 0, 0);
            for n in 0..200 {
                let origin = [96 * (n % 20), 101, 160 * (n / 20)];
                let plan = plan_of("piratecove", KitClass::Large, &large_tags(), origin, live);
                for resident in plan.unwrap().residents {
                    all += 1;
                    krampus +=
                        usize::from(resident.prefab.as_deref() == Some("biped_krampus_angry"));
                    promoted += usize::from(resident.promoted);
                }
            }
            (
                krampus as f64 / all as f64,
                promoted as f64 / all as f64,
                all,
            )
        };
        let (none, promoted, all) = krampus(&[]);
        assert_eq!(none, 0.0);
        assert!(
            all >= 6_000 && (0.025..=0.035).contains(&promoted),
            "{promoted}"
        );
        let (snowfest, ..) = krampus(&["snowfest"]);
        assert!((0.33..=0.47).contains(&snowfest), "{snowfest}");
    }

    /// A kit's 4 teleporters form one cycle, the same in two official instances
    /// of it.
    #[test]
    fn kit_teleporters_ring_alike() {
        let tags = [
            (7, [0, 38, 0]),
            (7, [4, 69, 4]),
            (7, [8, 7, 8]),
            (7, [12, 100, 12]),
        ];
        let order = |origin: [i32; 3]| {
            let plan = PortalPlan::official(&kit_dungeon("rainbowtree", &tags, origin));
            assert_eq!(cycle(&plan.teleporters).len(), 4);
            let local =
                |portal: &Portal| [0, 1, 2].map(|axis| portal.at[axis] - origin[axis] as f32);
            plan.teleporters.iter().map(local).collect::<Vec<_>>()
        };
        assert_eq!(order([0, 100, 0]), order([-1088, 101, 2754]));
    }

    /// Every name the gem worlds' kits and pools give is the roster's or a quest trvd runs, the
    /// Drowned World's swarms too, the Skylands'.
    #[test]
    fn gem_kits_name_known_mobs() {
        let quests = crate::world_quests::WorldQuests::builtin();
        let data = crate::data::Data::builtin();
        let known = |quest: &str| quests.runs(quest, &["snowfest"]);
        let skylands = crate::worlds::adventure2::WorldKey::of("skylands").unwrap();
        let books = [book(), skylands.file().kits.as_ref().unwrap()];
        for (kit, row) in books.iter().flat_map(|book| &book.rows) {
            let events = row.events.values().flatten();
            for (prefab, _) in row.residents.iter().chain(events) {
                assert!(
                    data.by_prefab(&format!("npc/{prefab}")).is_some(),
                    "{kit}: {prefab}"
                );
            }
            let named = row
                .quests
                .keys()
                .chain(row.bosses.keys())
                .chain(row.rooms.keys());
            for quest in named {
                assert!(known(quest), "{kit}: {quest}");
            }
        }
        for quest in quests.pools.values().flat_map(BTreeMap::keys) {
            assert!(known(quest), "{quest}");
        }
    }

    /// The Good Karma weeds grow only in the Drowned World's undead and fae zones, each a wild
    /// plant with its kind-78 interactive. Officially there are about 2.0 and 3.0 per 10,000 land
    /// columns (the weeds' share of their layer's rate there).
    #[test]
    fn karma_weeds_undead_fae_only() {
        use crate::adventure::harvest::{Form, HarvestTable};
        let table = HarvestTable::builtin();
        let file = crate::worlds::adventure2::WorldKey::of("drowned")
            .unwrap()
            .file();
        let weeds = "plant/harvesting_good_karma_weeds";
        let mut grown = Vec::new();
        for (zone, ..) in &file.zones {
            let layers = zone.layers.iter().filter_map(|layer| table.layer(layer));
            for layer in layers {
                let Some(plant) = layer.plants().find(|plant| plant.path == weeds) else {
                    continue;
                };
                let Form::Wild { interactive, .. } = &plant.form else {
                    panic!("{plant:?}");
                };
                assert_eq!(
                    interactive,
                    "plant/meta/harvesting_good_karma_weeds_interactive"
                );
                grown.push((zone.biome, layer.name.clone(), layer.rate_in(&zone.path)));
            }
        }
        // The layers' weed shares (data/harvest.yaml): 237 of 624 and 415 of 575.
        let expected = [
            (
                Biome::FloodUndead,
                "highlands_undead_harvesting",
                2.0 * 624.0 / 237.0,
            ),
            (Biome::FloodFae, "harvesting_fae", 3.0 * 575.0 / 415.0),
        ];
        assert_eq!(grown.len(), expected.len(), "{grown:?}");
        for ((biome, name, rate), (want, layer, at)) in grown.iter().zip(expected) {
            assert_eq!((*biome, name.as_str()), (want, layer));
            assert!((rate - at).abs() < 0.01, "{name}: {rate}");
        }
    }

    /// A Drowned World Large's end stamps its marker on its quest box, centred on
    /// the floor of the box's centre; the Radiant Ruins' rule on top of its cells; both
    /// unturned, their base over its highest cell.
    #[test]
    fn large_end_marks_quest_box() {
        use crate::worlds::{Realm, adventure2::WorldKey};
        use libretrv_content::blueprint::{Blueprint, Colour, Voxel};
        // One piece of 10 * 6 * 6 cells, the centres of its cells and of its box a half apart.
        let mut kit = kit_dungeon("k", &[], [0; 3]).kit.as_ref().clone();
        let mut shape = kit.pieces[0].shape.as_ref().clone();
        shape.bounds = BoundingBox {
            min: [0, 0, 0],
            max: [9, 5, 5],
        };
        kit.pieces[0].shape = Arc::new(shape);
        let layout = Layout {
            placed: vec![Placed {
                piece: 0,
                turns: 0,
                offset: [0, 0, 0],
            }],
            queries: 1,
        };
        let dungeon = PlacedDungeon::new(Arc::new(kit), layout, [100, 70, -50]);
        let voxel = |pos| Voxel {
            pos,
            block_type: 21,
            colour: Colour {
                r: 0xcd,
                g: 0x15,
                b: 0x15,
            },
            flags: 0,
        };
        let marker = Blueprint {
            version: 5,
            origin: None,
            bounds: None,
            voxels: vec![voxel([0, 0, 0]), voxel([1, 2, 0])],
            entities: Vec::new(),
        };
        // The fixture's palette with a red colour block.
        let mut palette = crate::test_rig::palette();
        palette
            .entries
            .push(libretrv_content::tables::PaletteEntry {
                index: 8,
                path: "placeable/block/color/red_02".into(),
                block_type: None,
                flags: None,
                value: None,
                raw: [Some(48), Some(0), Some(2 * 0xcd_1515)],
            });
        let catalog = crate::block::BlockCatalog::from_palette(&palette).unwrap();
        let marked = |at| -> Vec<[i32; 3]> {
            let cells = end_marks(&dungeon, Some(&marker), at, &catalog);
            cells.iter().map(|cell| cell.pos.to_array()).collect()
        };
        assert_eq!(marked(MarkAt::QuestBox), [[105, 76, -47], [106, 78, -47]]);
        assert_eq!(marked(MarkAt::Top), [[104, 76, -48], [105, 78, -48]]);
        // The Drowned World's file marks its Larges on their quest box; the Everdark's none.
        let of = |key| large_end_mark(Realm::Adventure2(WorldKey::of(key).unwrap()));
        assert_eq!(of("drowned"), Some(MarkAt::QuestBox));
        assert_eq!(of(crate::worlds::adventure2::EVERDARK), None);
    }

    #[test]
    fn spot_mob_on_block_centre() {
        assert_eq!(stand([1, 2, -3]), [1.5, 2.0, -2.5]);
    }

    /// Hard stone: 500 hard, past the block tool's 300 (crate::dungeon_reach).
    const STONE: u16 = 51;

    /// [`dungeon`] of `tags` with its piece's cells: a stone floor under its whole box, and, with
    /// `sealed`, a stone shell round the boss's room, 13 blocks across and 6 high, the root's plug
    /// in its middle.
    fn built(tags: &[(u8, [i32; 3])], sealed: bool) -> (PlacedDungeon, DungeonCells) {
        use crate::dungeons::MemoryPieces;
        use libretrv_content::dungeon::{PieceCell, PieceCells};
        let mut at: Vec<[i32; 3]> = Vec::new();
        for x in -20..=20 {
            for z in -20..=20 {
                at.push([x, 0, z]);
                let shell = (x.abs() == 6 && z.abs() <= 6) || (z.abs() == 6 && x.abs() <= 6);
                if sealed && shell {
                    at.extend((1..=6).map(|y| [x, y, z]));
                }
                if sealed && x.abs() < 6 && z.abs() < 6 {
                    at.push([x, 6, z]);
                }
            }
        }
        let cells = at.into_iter().map(|pos| PieceCell {
            pos,
            kind: STONE,
            data: 0,
        });
        let mut source = MemoryPieces::new();
        let piece = PieceCells {
            cells: cells.collect(),
            ..PieceCells::default()
        };
        source.insert(PathBuf::from("room"), piece);
        let placed = dungeon(tags);
        let cells = placed.cells(&source, true).unwrap();
        (placed, cells)
    }

    #[test]
    fn questless_layout_exits_by_boss() {
        let (placed, cells) = built(&[(4, [0, 1, 0]), (1, [5, 1, 5])], false);
        assert!(PortalPlan::official(&placed).quest.is_empty());
        let plan = PortalPlan::of(&placed, &cells);
        let reach = DungeonReach::of(&placed, &cells);
        let props: Vec<Prop> = plan.quest.iter().map(|portal| portal.prop).collect();
        assert_eq!(props, [Prop::Completion, Prop::Outside]);
        let (exit, start) = (plan.quest[0], plan.quest[1]);
        assert_eq!((exit.to, start.to), (start.at, exit.at));
        assert!(reach.exits(&plan.quest));
        // Three blocks across from the boss, on the floor; the other three from it.
        let boss = stand([100, 71, -50]);
        let across = |a: [f32; 3], b: [f32; 3]| (a[0] - b[0]).abs().max((a[2] - b[2]).abs());
        assert!(across(exit.at, boss) >= 3.0 && across(start.at, exit.at) >= 3.0);
        assert!(plan.quest.iter().all(|portal| portal.at[1] == 71.0));
        assert!(plan.teleporters.is_empty());
    }

    #[test]
    fn sealed_boss_room_gets_exit() {
        // Its one exit portal outside the room, leading to itself.
        let tags = [(4, [0, 1, 0]), (8, [10, 1, 10])];
        let (placed, cells) = built(&tags, true);
        let official = PortalPlan::official(&placed).quest;
        assert_eq!(official.len(), 1);
        let reach = DungeonReach::of(&placed, &cells);
        assert_eq!(reach.sealed(), Some(true));
        assert!(!reach.exits(&official));
        let plan = PortalPlan::of(&placed, &cells);
        let props: Vec<Prop> = plan.quest.iter().map(|portal| portal.prop).collect();
        assert_eq!(props, [Prop::Completion, Prop::Completion]);
        // The new one in the room leads to the layout's, outside, which leads back in.
        let (room, outside) = (plan.quest[0], plan.quest[1]);
        assert!(reach.from_boss(room.at) && !reach.from_open(room.at));
        assert_eq!(
            (room.to, outside.at, outside.to),
            (official[0].at, official[0].at, room.at)
        );
        assert!(reach.exits(&plan.quest));
    }

    #[test]
    fn sealed_room_gets_teleporter_pair() {
        // One teleporter spot, which the exe leaves bare, and the quest portals in the room and
        // outside it.
        let tags = [
            (4, [0, 1, 0]),
            (7, [10, 1, 10]),
            (8, [3, 1, 0]),
            (11, [12, 1, 12]),
        ];
        let (placed, cells) = built(&tags, true);
        assert!(PortalPlan::official(&placed).teleporters.is_empty());
        let reach = DungeonReach::of(&placed, &cells);
        assert_eq!(reach.sealed(), Some(true));
        assert_eq!(reach.linked(&[]), Some(false));
        let plan = PortalPlan::of(&placed, &cells);
        assert_eq!(plan.quest, PortalPlan::official(&placed).quest);
        let [outside, inside] = plan.teleporters[..] else {
            panic!("{:?}", plan.teleporters);
        };
        assert!(reach.from_open(outside.at) && reach.from_boss(inside.at));
        assert_eq!((outside.to, inside.to), (inside.at, outside.at));
        assert_eq!(reach.linked(&plan.teleporters), Some(true));
        // Outside the shell on the ground, by the entrance (the plug's cell is the room's middle),
        // not on its roof.
        let across = (outside.at[0] - 100.5)
            .abs()
            .max((outside.at[2] + 49.5).abs());
        assert!(across >= 6.0 && outside.at[1] == 71.0, "{outside:?}");
    }
}

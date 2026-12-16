//! Dungeons come alive: the mobs of a dungeon a player comes near, its boss, the chest its boss
//! leaves and its portals ([`PortalPlan`]). The runs are ours until a capture shows a dungeon's run.
//!
//! A dungeon wakes when a living player comes within `wake_reach` blocks of its pieces
//! ([`crate::AdventureGround::dungeons_covering`]), standing its boss ([`boss_of`]), mini bosses
//! and mobs, each drawn by weight from its biome's lists with a seed of its spot (biomes.yaml
//! `bosses`, `large_bosses`, `mini_bosses`, `dungeon_mobs`; [`crate::data::MobDraw`]); when its
//! boss dies it is cleared, with a chest ([`Prop::Chest`]) and its quest portals, and it sleeps
//! after `sleep_after` without a player near. The dungeons are looked at every `check`, not every
//! tick (data/tuning.yaml's `dungeons`). The props live on the instance's component stores
//! (`entities.rs`). A dungeon whose biome's row stands no mob at its spots (biomes.yaml
//! `dungeons.mobs`, the Sky Realm's lairs, whose boss spot holds a Dark Heart) wakes
//! `standing_reach` away, with its pieces' stations
//! ([`crate::dungeons::PlacedDungeon::objects`]); its end comes from its quest ([`end_marks`]).
//! The sources of the rules:
//! - A chest takes `chest_per_hit` of its MaxHealth a hit (ours, INFERRED), plays its death at 0
//!   and goes `break_removal` later (OBSERVED, S1's chest: `SetHealthLocal` 2, 1, 0 at three hits,
//!   its removal 74 ms after the last); bullets meet its prefab's box (`sweep::Aabb`, FACT kind 2,
//!   mask 209).
//! - A dungeon's portals are a plan of its layout ([`PortalPlan`], the exe's rules, FACT): its
//!   teleporters stand from the first time a player comes within `standing_reach` of it, whether
//!   it wakes or not, its quest portals from its quest's end; neither goes when it sleeps
//!   (OBSERVED: the same ids on view re-entry, the portals of dungeons cleared earlier standing).
//!   A portal takes a player standing within `portal_reach` to its next one's place exactly.
//! - A reward nobody took yet ([`Prop::is_reward`]: a chest with hits left, a vault a member may
//!   still open) stands across its dungeon's sleep and its world's idle stop as a portal does, its
//!   hits and lock as they were (ours: no capture leaves a chest unbroken).
//! - A Shadow Tower room ([`crate::pads::RoomRun`]) wakes with its floor's mobs and its
//!   Cursed Skulls ([`crate::skulls`]), and is cleared with its boss spot's quest: a shadow chest
//!   ([`Prop::ShadowChest`]), its completion portals to the room's exit or, in a quiet part, its
//!   arrival (ours), a floor's last room its vault ([`crate::locks`]), the run's floor cleared at
//!   its last room ([`crate::WorldEvent::FloorCleared`]).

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

/// How long after their births a dungeon's mobs are activated (OBSERVED: 40 ms after `!spawn`'s
/// official births, docs/flows.md section 4).
pub(crate) const ACTIVATE_AFTER: Duration = Duration::from_millis(40);

/// A cleared dungeon's prop; its prefab is biomes.yaml's
/// ([`crate::data::Data::prop_prefab`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Prop {
    /// The boss's chest, of the dungeon's biome and class.
    Chest(Biome, KitClass),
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
    /// A Radiant prism its Dark Heart stands, which any hit breaks ([`crate::dark_hearts`]).
    Prism,
    /// A floor's run's vault, its last room's chest ([`crate::locks`]).
    Vault,
    /// The Everdark Vault, the Shadow Colosseum's chest ([`crate::invasions`]).
    InvasionVault,
    /// The tiny quest offer the Shadow Colosseum's quest leaves beside its vault.
    Offer,
    /// A delve's device (plan §1.3): its kind here, its prefab, tier and state on the device store
    /// ([`crate::delves::devices::DelveDevice`]), its prefab not biomes.yaml's.
    Delve(crate::delves::devices::DeviceKind),
}

impl Prop {
    /// Whether it is a chest, which hits break.
    #[must_use]
    pub const fn is_chest(self) -> bool {
        matches!(self, Self::Chest(..) | Self::ShadowChest | Self::QuestChest)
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

    /// Whether it is a portal, which stands until the world goes ([`PortalPlan`]).
    #[must_use]
    pub const fn is_portal(self) -> bool {
        matches!(self, Self::Completion | Self::Outside | Self::Teleporter)
            || matches!(self, Self::Delve(DeviceKind::Portal))
    }

    /// Whether it is a reward its players take, a chest or a vault, which stands until taken
    /// (module docs).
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
            Self::Chest(biome, _) => Some(biome),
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

/// The row of biomes.yaml's props that placed a chest, `props.chests` or its own, which trvd's
/// rewards of play go by: a lair and a Shadow Tower room's quest
/// place the same prefab, so the prefab cannot tell them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChestRole {
    /// `props.chests.lair`, a crowd lair's, an outpost's and a shrine's too.
    Lair,
    /// A large dungeon's room's (its lesser boss's) quest's end, whose chest is a lair's
    /// (`crate::kill_quests`): no prop's row, its quest credits it.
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
    /// A delve tier's end, its boss's death (`delves::records`): no chest, but a quest's rewards.
    DelveTier,
}

/// Where a dungeon starts, a Shadow Tower room's exit and the admin's start: its outside spot
/// (tag 11, FACT `QuestTeleporterOutside`) when it has one, else the cell above its root's plug,
/// its entrance (ours).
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

/// Where `dungeon`'s boss stands: its first boss spot (tag 4), else its first quest spot (tag 3),
/// in placing order (module docs). The roster's, the world map's record of a lair and the lair
/// sites' gap take it ([`PlacedDungeon::record_spot`]).
#[must_use]
pub fn boss_of(dungeon: &PlacedDungeon) -> Option<[i32; 3]> {
    first_boss(&dungeon.spots()).map(|(_, at)| at)
}

/// The boss's spot among `spots` ([`boss_of`]), and which kind it is.
fn first_boss(spots: &[(Spot, [i32; 3])]) -> Option<(Spot, [i32; 3])> {
    let first = |wanted| spots.iter().find(|(spot, _)| *spot == wanted);
    first(Spot::Boss).or_else(|| first(Spot::Quest)).copied()
}

/// A dungeon's portals, from its layout: where each stands and where it takes a player
/// ([`crate::dungeons::Spot`]'s tags; the exe's rules, FACT, docs/worldgen.md section 9).
///
/// - Teleporters (`portal_dungeonbasic`): every teleporter spot (tag 7) in placing order, shuffled
///   by the exe's swap rule (`FUN_1407e3170`: for each `i` from 1, `j` = a draw modulo `i + 1`,
///   swap `i` and `j`) with draws of the dungeon's own (ours: [`portal_seed`]), each leading to the
///   next and the last to the first; none for a layout of fewer than two (`FUN_1407e32a0`). OBSERVED:
///   every teleporter's partner mutual in pairs, three consecutive ones in a ring of three.
/// - Quest portals (`FUN_14093d310`): "Dungeon Exit Portal" (`portal_questcompleted`) on every
///   completion spot (tag 8), then "Dungeon Complete Portal" (`portal_questoutside`) on every
///   outside spot (tag 11), in placing order, in a ring the same way, a lone one leading to itself;
///   none for a layout with neither tag (INFERRED: the list holds the layout's cells alone).
///   OBSERVED: the official quests' lists, tag-8 cells first, and the Radiant refuge's 4 portals
///   on its 4 tag-8 cells at its first Dark Heart's end.
/// - Each stands on its cell's centre ([`stand`]) and takes a player to the next one's place
///   exactly (OBSERVED: `TeleportTo` the linked portal's position, 9 of 9).
///
/// Those are [`PortalPlan::official`]. Ours, the owner's rule that every dungeon's boss leaves an
/// exit and every sealed boss room has a way in ([`PortalPlan::of`], with the walks of
/// [`DungeonReach`]; the exe adds neither, FACT: no fallback in `FUN_14093d310`, and a layout
/// without the tags stands no portal, OBSERVED 4 of 4 such quest ends):
/// - when no quest portal stands in the boss's room and takes a player to a place the open air
///   walks to, a "Dungeon Exit Portal" stands in the room by the boss, first in the ring, where
///   none of the quest portals stands there; and when that still leaves no exit, a "Dungeon Complete
///   Portal" at the entrance, next after the first portal in the room;
/// - when the boss's room is sealed and no teleporter leads into it, a teleporter at the entrance
///   and one in the room by the boss, leading to each other, beside the layout's ring.
///
/// A boss buried in its layout's blocks ([`DungeonReach::buried`]) has no room for either: its
/// plan stays the exe's; so does one where the world's cells, as a player is shown them, leave a
/// portal of ours or its place no room to stand (`Instance::standing_plan`).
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
    /// Where it stands.
    pub at: [f32; 3],
    /// Where it takes a player: its next one's place.
    pub to: [f32; 3],
}

impl PortalPlan {
    /// The portals of `dungeon`, whose cells are `cells` (type docs): the exe's, with ours where
    /// they leave its boss no exit or its sealed boss room no way in. The Shadow Colosseum's are
    /// the exe's alone, none: its arena is open to the air, and the official stood no portal at its
    /// fight's end (OBSERVED c1101b conn 8; its kit holds neither tag), OWNER 2026-12-15.
    #[must_use]
    pub fn of(dungeon: &PlacedDungeon, cells: &DungeonCells) -> Self {
        if crate::invasions::colosseum_of(dungeon).is_some() {
            return Self::official(dungeon);
        }
        let reach = DungeonReach::of(dungeon, cells);
        Self::official(dungeon).with_ways(dungeon, &reach)
    }

    /// The exe's portals of `dungeon`, from its layout's tags alone (type docs).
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

    /// The plan with ours where it leaves the boss of `dungeon`, walked as `reach` says, no exit
    /// or its sealed room no way in (type docs).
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
/// (splitmix64, ours).
fn shuffle<T>(items: &mut [T], seed: u64) {
    let mut state = seed;
    for i in 1..items.len() {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let j = crate::worldgen::mix(state) % (i as u64 + 1);
        items.swap(i, usize::try_from(j).unwrap_or(0));
    }
}

/// The seed of `dungeon`'s teleporters' shuffle: its kit's name and its root's plug (ours: the
/// official draws are the layout's RNG, not ported).
#[must_use]
pub fn portal_seed(dungeon: &PlacedDungeon) -> u64 {
    use crate::worldgen::mix;
    let name = dungeon.kit.name.bytes();
    let name = name.fold(0xCBF2_9CE4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3)
    });
    let [x, y, z] = dungeon.origin.map(|v| u64::from(v.cast_unsigned()));
    mix(name ^ mix(x ^ mix(y ^ mix(z))))
}

/// What the end of `dungeon`'s quest stamps over it ([`crate::Registry::end_dungeon_quest`]; its
/// quest portals are its [`PortalPlan`]'s): with the quest marker blueprint `marker`, its voxels as
/// the nearest blocks of `catalog` ([`crate::block::BlockCatalog::nearest`]), unturned, its origin
/// on top of the dungeon's box, centred in x and z, a cell above its highest. OBSERVED, the Radiant
/// Ruins: both ends built the archive's `poi/red_x` (29 × 29 × 6, upright, 1,120 cells) in one
/// change, kept, the first centred on its quest's box, its base on the box's top. INFERRED: the box
/// (0xC0 f9) is the layout's, its top just over the highest cell; the marker's kind-21 colours
/// stand as the palette's nearest, which a world's edits hold.
#[must_use]
pub fn end_marks(
    dungeon: &PlacedDungeon,
    marker: Option<&libretrv_content::blueprint::Blueprint>,
    catalog: &crate::block::BlockCatalog,
) -> Vec<crate::events::BlockChange> {
    let Some(marker) = marker else {
        return Vec::new();
    };
    let (low, high) = dungeon.bounds();
    let anchor = [
        (low[0] + high[0]).div_euclid(2),
        high[1] + 1,
        (low[2] + high[2]).div_euclid(2),
    ];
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

/// Where a dungeon's mobs stand: its boss, its elites and its enemies, as spots of the world
/// ([`PlacedDungeon::spots`], module docs).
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
    /// The roster of `dungeon` within the caps of `dungeons` (module docs).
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
        // A boss at a quest spot stands at the first, the elites at the others.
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
    /// Its totems standing: a run's room's, an adventure dungeon's skull spots'
    /// ([`crate::skulls`]).
    pub(crate) totems: Vec<crate::skulls::Totem>,
    /// A run's room's totems gone whose quests ended, the quests kept.
    pub(crate) ended_quests: Vec<crate::skulls::Totem>,
    /// A mob-less lair's Dark Heart ([`crate::dark_hearts`]).
    pub(crate) heart: Option<crate::dark_hearts::Heart>,
    /// Where its trap cells stand ([`crate::dungeons::DungeonCells::traps`]).
    pub(crate) traps: Vec<BlockPos>,
    /// Its parts whose gates still stand ([`crate::traps`]).
    pub(crate) gates: Vec<Gated>,
    /// An adventure dungeon's elites, by their quest spots.
    pub(crate) elites: Vec<([i32; 3], EntityId)>,
    /// When each of its shooting and falling traps looks next ([`crate::traps`]).
    pub(crate) shots: BTreeMap<BlockPos, Instant>,
    /// Since when no player has been near it.
    pub(crate) quiet_since: Option<Instant>,
}

/// A part of a dungeon whose gates stand ([`crate::traps::gated`]): their cells, and the quest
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
    /// Its run: a dungeon's by the cell of its root's plug ([`Runs`]), a delve device's by its
    /// tier ([`RunKey`]).
    pub(crate) run: RunKey,
    /// Where a portal takes a player: its next one's place ([`PortalPlan`]), or a run's room's
    /// exit, in a quiet part its arrival; `None` for any other prop.
    pub(crate) partner: Option<[f32; 3]>,
}

/// What a prop belongs to (plan §1.3): a dungeon's run, by the cell of its root's plug, or a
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
    /// order found: the world map lists them after its own ([`crate::Instance::found_dungeons`]).
    pub(crate) found: Vec<(
        crate::zones::Hex,
        std::sync::Arc<crate::dungeons::PlacedDungeon>,
    )>,
    /// The dungeons whose teleporters stand ([`PortalPlan`]), by the cell of their root's plug.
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
    /// The objects of the mob-less dungeons woken, their stations, to stand where no object does
    /// ([`crate::Registry::place_standing_objects`]).
    pub(crate) standing: Vec<crate::objects::ObjectSpec>,
    /// The vaults standing, by entity, and their locks ([`crate::locks`]).
    pub(crate) vaults: BTreeMap<EntityId, crate::locks::Vault>,
    /// The waves' loot due ([`crate::skulls`]).
    pub(crate) wave_loot: Vec<crate::skulls::WaveLoot>,
    /// When a run's first totem first started: the run's clock's start
    /// ([`crate::WorldEvent::FloorCleared`], [`crate::skulls`]).
    pub(crate) started: Option<Instant>,
    /// A Pinnacle's dead taken to be raised, and when ([`crate::skulls`]).
    pub(crate) raising: Vec<(Instant, crate::events::SessionId)>,
}

/// The centre of the block cell `at`, on its floor: where a mob or prop of a spot stands.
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
            name: "k".into(),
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
        PlacedDungeon::new(Arc::new(kit), layout, [100, 70, -50])
    }

    fn caps() -> &'static Dungeons {
        &crate::data::Data::builtin().tuning().dungeons
    }

    #[test]
    fn a_roster_takes_the_boss_elites_and_spread_enemies() {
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
        // The Dreadnought's arena's tags: one stationary target, on the boss spot's column at its
        // own height.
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
    fn teleporters_ring_every_end_and_quest_portals_ring_tag_8_then_tag_11() {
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

    #[test]
    fn a_spot_s_mob_stands_on_its_block_centre() {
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
    fn a_layout_without_quest_spots_leaves_an_exit_by_its_boss_to_its_entrance() {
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
    fn a_sealed_boss_room_whose_quest_portals_stand_outside_gets_an_exit_in_it() {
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
    fn a_sealed_boss_room_with_no_teleporter_in_gets_a_pair_from_the_entrance() {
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

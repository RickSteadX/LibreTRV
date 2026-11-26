//! Dungeons come alive: the mobs of a dungeon a player comes near, its boss, and the chest and
//! completion portal its boss leaves. All of it is ours until a capture shows a dungeon's run.
//!
//! A dungeon wakes when a living player comes within `wake_reach` blocks of its pieces
//! ([`crate::AdventureGround::dungeons_covering`]), standing its boss ([`boss_of`]), elites and
//! mobs; when its boss dies it is cleared, with a chest ([`Prop::Chest`]) and completion portals
//! ([`Prop::Completion`]), and it sleeps after `sleep_after` without a player near. The dungeons
//! are looked at every `check`, not every tick (data/tuning.yaml's `dungeons`). The props live on
//! the instance's component stores (`entities.rs`). A dungeon whose biome's row stands no mob at
//! its spots (biomes.yaml `dungeons.mobs`, the Sky Realm's lairs, whose boss spot holds a Dark
//! Heart) wakes `standing_reach` away, so that its teleporters stand wherever a player sees it
//! (OBSERVED: the Radiant Ruins' teleporters are standing world entities), with its pieces'
//! stations ([`crate::dungeons::PlacedDungeon::objects`]); its end comes from its quest
//! ([`end_marks`]). The sources of the rules:
//! - A chest takes `chest_per_hit` of its MaxHealth a hit (ours, INFERRED), plays its death at 0
//!   and goes `break_removal` later (OBSERVED, S1's chest: `SetHealthLocal` 2, 1, 0 at three hits,
//!   its removal 74 ms after the last); bullets meet its prefab's box (`sweep::Aabb`, FACT kind 2,
//!   mask 209).
//! - A dungeon's teleporters (tag 7, [`Prop::Teleporter`]) pair in order of height (ours: 100 of
//!   the 172 assembled layouts hold exactly two, OBSERVED; INFERRED the pairing, the PS4
//!   stub's "teleporter pair").
//! - A completion portal is the "Dungeon Exit Portal": "Press `[HK:Loot]` to teleport to the start
//!   of this dungeon" (FACT, the install's text for its sign), to the dungeon's start
//!   ([`start_of`]).
//! - A Shadow Tower room ([`crate::pads::RoomRun`]) wakes with its floor's mobs and its
//!   Cursed Skulls ([`crate::skulls`]), and is cleared with its boss spot's quest: a shadow chest
//!   ([`Prop::ShadowChest`]), a floor's last room its vault ([`crate::locks`]), the run's floor
//!   cleared at its last room ([`crate::WorldEvent::FloorCleared`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::data::Dungeons;
use crate::dungeons::{KitClass, PlacedDungeon, Spot};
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
    /// The completion portal.
    Completion,
    /// One end of a teleporter pair.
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
        self.is_chest() || matches!(self, Self::Prism)
    }

    /// Whether the Loot key or a hit starts its quest: a Cursed Skulls totem or a Dark Heart.
    #[must_use]
    pub const fn triggers(self) -> bool {
        matches!(self, Self::Skulls | Self::DarkHeart)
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
            Self::Vault => Some(ChestRole::Vault),
            Self::Completion | Self::Teleporter | Self::Skulls | Self::DarkHeart | Self::Prism => {
                None
            }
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
}

/// Where a dungeon starts, which its completion portals take a player to (module docs): its exit
/// spot (tag 11) when it has one, else the cell above its root's plug, its entrance (ours: the
/// exit tag's meaning is the PS4 stub's, INFERRED).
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

/// What the end of `dungeon`'s quest puts in the world ([`crate::Registry::end_dungeon_quest`]): a
/// completion portal on each of its completion spots (tag 8), where each stands; and, with the
/// quest marker blueprint `marker`, its voxels as the nearest blocks of `catalog`
/// ([`crate::block::BlockCatalog::nearest`]), unturned, its origin on top of the dungeon's box,
/// centred in x and z, a cell above its highest. OBSERVED, the Radiant Ruins: the refuge's 4
/// portals stood on its 4 tag-8 cells at the first Dark Heart's end, and both ends built the
/// archive's `poi/red_x` (29 × 29 × 6, upright, 1,120 cells) in one change, kept, the first
/// centred on its quest's box, its base on the box's top. INFERRED: the box (0xC0 f9) is the
/// layout's, its top just over the highest cell; the marker's kind-21 colours stand as the
/// palette's nearest, which a world's edits hold.
#[must_use]
pub fn end_marks(
    dungeon: &PlacedDungeon,
    marker: Option<&libretrv_content::blueprint::Blueprint>,
    catalog: &crate::block::BlockCatalog,
) -> (Vec<[f32; 3]>, Vec<crate::events::BlockChange>) {
    let portals = dungeon.spots().into_iter();
    let portals = portals.filter(|(spot, _)| *spot == Spot::Completion);
    let portals = portals.map(|(_, at)| stand(at)).collect();
    let Some(marker) = marker else {
        return (portals, Vec::new());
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
    (portals, cells)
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
    /// Its completion spots.
    pub completions: Vec<[i32; 3]>,
    /// Its teleporter pairs (module docs).
    pub teleporters: Vec<([i32; 3], [i32; 3])>,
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
        let mut completions = of(Spot::Completion);
        completions.truncate(dungeons.portals);
        let mut ends = of(Spot::Teleporter);
        ends.sort_by_key(|at| (std::cmp::Reverse(at[1]), at[0], at[2]));
        let teleporters = ends
            .as_chunks::<2>()
            .0
            .iter()
            .take(dungeons.teleporters)
            .map(|&[a, b]| (a, b))
            .collect();
        Self {
            boss: boss.map(|(_, at)| at),
            elites: quests,
            enemies,
            completions,
            teleporters,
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
    /// A run's room's totems standing ([`crate::skulls`]).
    pub(crate) totems: Vec<crate::skulls::Totem>,
    /// Those gone whose quests ended, the quests kept.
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

/// A part of a dungeon whose gates stand ([`crate::traps`]): their cells, and the quest spots
/// whose quests open them once all have ended.
#[derive(Debug, Clone)]
pub(crate) struct Gated {
    pub(crate) cells: Vec<BlockPos>,
    pub(crate) quests: Vec<[i32; 3]>,
}

/// A dungeon's prop, its prop store entry (`entities.rs`): what it is, its run and where a
/// teleporter takes a player. Its place and a chest's vitals are on the stores.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RunProp {
    pub(crate) prop: Prop,
    /// Its run, by the cell of its root's plug ([`Runs`]).
    pub(crate) run: [i32; 3],
    /// Where a teleporter takes a player, its partner's spot, or a run's room's completion portal
    /// in a quiet part, the room's arrival.
    pub(crate) partner: Option<[f32; 3]>,
}

/// The woken dungeons of a world, by the cell of their root's plug, and those cleared.
#[derive(Debug, Default)]
pub(crate) struct Runs {
    pub(crate) runs: BTreeMap<[i32; 3], Run>,
    pub(crate) cleared: BTreeSet<[i32; 3]>,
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
        assert_eq!(roster.enemies[1], [92, 71, -43]);
        assert_eq!(roster.completions, [[105, 71, -50]]);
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

    #[test]
    fn teleporter_ends_pair_from_the_highest_down() {
        let tags = [
            (7, [0, 1, 0]),
            (7, [3, 9, 0]),
            (7, [5, 5, 0]),
            (7, [1, 20, 0]),
            (7, [2, 0, 0]),
        ];
        let roster = Roster::of(&dungeon(&tags), caps());
        assert_eq!(
            roster.teleporters,
            [
                ([101, 90, -50], [103, 79, -50]),
                ([105, 75, -50], [100, 71, -50])
            ]
        );
    }

    #[test]
    fn a_spot_s_mob_stands_on_its_block_centre() {
        assert_eq!(stand([1, 2, -3]), [1.5, 2.0, -2.5]);
    }
}

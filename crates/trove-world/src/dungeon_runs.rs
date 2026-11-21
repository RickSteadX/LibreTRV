//! Dungeons come alive (docs/worlds-plan.md step W11): the mobs of a dungeon a player comes near,
//! its boss, and the chest and completion portal its boss leaves. All of it is ours until a
//! capture shows a dungeon's run (docs/worlds-plan.md section 4, steps 3 and 4).
//!
//! - A dungeon wakes when a living player comes within `wake_reach` blocks of its pieces
//!   ([`crate::AdventureGround::dungeons_covering`]): its boss stands at its boss spot
//!   ([`boss_of`]: the first [`Spot::Boss`], else the first [`Spot::Quest`]), up to `elites`
//!   elites at its other quest spots and up to `enemies` mobs spread over its enemy spots, of
//!   its biome's kinds (data/biomes.yaml) with the world's tier's stats
//!   ([`crate::mobs::TierStats::of`]), within the world's `max_mobs`; one whose boss finds no
//!   room waits for a later look. A cleared dungeon wakes without its boss.
//! - When its boss dies the dungeon is cleared: a chest of its class ([`Prop::Chest`], a recipe
//!   lair's the recipe chest, biomes.yaml `props.chests`) appears where the boss fell and a
//!   completion portal ([`Prop::Completion`]) at each completion spot, at most `portals`, or
//!   beside the chest when it has none, and its traps switch off ([`crate::traps`]). It stays
//!   cleared while the world is loaded. Its turrets shoot while it is awake, and in a shadow
//!   dungeon a part's barricades open earlier once the elites at its quest spots are gone
//!   ([`crate::traps`]).
//! - The chest breaks: each hit that lands on it takes biomes.yaml's `chest_per_hit` (1) of its
//!   own prefab's MaxHealth in whole hits ([`crate::WorldContent::chest_health`], the prop
//!   birth), whether a strike's (landed last; a shot's only when it met no mob or player) or a
//!   player's engine hit, and whatever it deals, 0 included (ours, INFERRED); at 0 it plays its
//!   death and goes `break_removal` later (OBSERVED, S1's chest: `SetHealthLocal` 2, 1, 0 at
//!   three hits, its removal 74 ms after the last). Explosions and finders reach it by its feet,
//!   in our target column; bullets and their areas meet its prefab's box (`sweep::Aabb`, FACT
//!   kind 2, mask 209: a bullet's group meets it). Its loot falls for the player whose chain
//!   broke it ([`crate::drops::of_chest`]).
//! - The props live on the instance's component stores (`entities.rs`, the prop birth): their
//!   place, a chest's vitals and team from its prefab, and their prop store entry (`RunProp`).
//! - A dungeon's teleporters (tag 7, [`Prop::Teleporter`]) stand while it is awake. Its tag-7
//!   spots pair in order of height, the highest two, then the next two; each end of a pair takes
//!   a player within `portal_reach` who uses it to the other (ours: 100 of the owner's 172
//!   assembled layouts hold exactly two tag-7 spots, most one above the other, OBSERVED; that
//!   they pair so is INFERRED, the PS4 stub's "teleporter pair").
//! - A completion portal is the "Dungeon Exit Portal": "Press `[HK:Loot]` to teleport to the start
//!   of this dungeon" (FACT, the install's text for its sign). Its use takes the player to the
//!   dungeon's start ([`start_of`]).
//! - When no living player has been within `wake_reach` of it for `sleep_after`, it sleeps:
//!   its mobs and props go.
//! - A Shadow Tower room ([`crate::pads::RoomRun`], step T4) wakes without a boss or elites, its
//!   enemy spots taking its floor type's mobs at its floor's level, and with its Cursed Skulls
//!   ([`crate::skulls`]), which in a Pinnacle summon its floor's Titan (step T13B). It is cleared
//!   once the quest of its boss spot's skulls has ended: a shadow chest ([`Prop::ShadowChest`]), a
//!   floor's last room its vault ([`crate::locks`]), at its boss spot's quest's rewards, its
//!   completion portals and its next portal opened. Its completion portals take a player to its
//!   exit, or from a quiet part to its arrival, and its open next portal to the next room's arrival
//!   ([`crate::pads::RoomRun`]). The last room's clear clears the run's floor for every player
//!   present ([`crate::WorldEvent::FloorCleared`], step T9).
//!
//! The dungeons are looked at every `check`, not every tick (data/tuning.yaml's `dungeons`).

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
pub const ACTIVATE_AFTER: Duration = Duration::from_millis(40);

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
    /// A floor's run's vault, its last room's chest ([`crate::locks`]).
    Vault,
}

impl Prop {
    /// Whether it is a chest, which hits break.
    #[must_use]
    pub const fn is_chest(self) -> bool {
        matches!(self, Self::Chest(..) | Self::ShadowChest | Self::QuestChest)
    }

    /// The row of biomes.yaml's props that places it, for a chest ([`ChestRole`]).
    #[must_use]
    pub const fn chest_role(self) -> Option<ChestRole> {
        match self {
            Self::Chest(_, KitClass::Recipe) => Some(ChestRole::Recipe),
            Self::Chest(_, KitClass::Large) => Some(ChestRole::Large),
            Self::Chest(..) => Some(ChestRole::Lair),
            Self::ShadowChest => Some(ChestRole::ShadowChest),
            Self::QuestChest => Some(ChestRole::QuestChest),
            Self::Vault => Some(ChestRole::Vault),
            Self::Completion | Self::Teleporter | Self::Skulls => None,
        }
    }
}

/// The row of biomes.yaml's props that placed a chest, `props.chests` or its own, which troved's
/// rewards of play go by (rewards design section 2.5): the large dungeons still place the small
/// prefab, so the prefab cannot tell them.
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
    #[allow(clippy::cast_precision_loss)]
    [at[0] as f32 + 0.5, at[1] as f32, at[2] as f32 + 0.5]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dungeons::{Layout, Placed, PlacedDungeon};
    use std::path::PathBuf;
    use trove_content::blueprint::BoundingBox;
    use trove_content::dungeon::{Joint, Kit, KitKind, KitPiece, PieceShape};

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
        // own height (Shadow Titans steps DN4 and T5).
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

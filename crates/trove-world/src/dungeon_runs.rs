//! Dungeons come alive (docs/worlds-plan.md step W11): the mobs of a dungeon a player comes near,
//! its boss, and the chest and completion portal its boss leaves. All of it is ours until a
//! capture shows a dungeon's run (docs/worlds-plan.md section 4, steps 3 and 4).
//!
//! - A dungeon wakes when a living player comes within [`WAKE_REACH`] blocks of its pieces
//!   ([`crate::AdventureGround::dungeons_covering`]): its boss stands at its boss spot (the first
//!   [`Spot::Boss`], or a lair's first [`Spot::Quest`]), up to [`RUN_ELITES`] elites at its other
//!   quest spots and up to [`RUN_ENEMIES`] mobs spread over its enemy spots, of its biome's kinds
//!   ([`boss_kind`], [`enemy_kind`]) with the world's tier's stats
//!   ([`crate::mobs::TierStats::of`]). A cleared dungeon wakes without its boss.
//! - When its boss dies the dungeon is cleared: a chest ([`Prop::Chest`]) appears where the boss
//!   fell and a completion portal ([`Prop::Completion`]) at each completion spot, at most
//!   [`RUN_PORTALS`], or beside the chest when it has none. It stays cleared while the world is
//!   loaded.
//! - The chest breaks: each strike that reaches it takes one of its [`CHEST_HEALTH`], whatever its
//!   damage, and at 0 it plays its death and goes [`BREAK_REMOVAL`] later (OBSERVED, S1's chest:
//!   `SetHealthLocal` 2, 1, 0 at three hits, its removal 74 ms after the last). Its loot falls for
//!   the player who broke it ([`crate::drops::of_chest`]).
//! - A dungeon's teleporters (tag 7, [`Prop::Teleporter`], `portal_dungeonbasic`) stand while it
//!   is awake. Its tag-7 spots pair in order of height, the highest two, then the next two; each
//!   end of a pair takes a player within [`PORTAL_REACH`] who uses it to the other (ours: 100 of
//!   the owner's 172 assembled layouts hold exactly two tag-7 spots, most one above the other,
//!   OBSERVED; that they pair so is INFERRED, the PS4 stub's "teleporter pair").
//! - A completion portal is the "Dungeon Exit Portal": "Press `[HK:Loot]` to teleport to the start
//!   of this dungeon" (FACT, the install's text for its sign). Its use takes the player to the
//!   dungeon's start ([`start_of`]).
//! - When no living player has been within [`WAKE_REACH`] of it for [`SLEEP_AFTER`], it sleeps:
//!   its mobs and props go.
//!
//! The dungeons are looked at every [`CHECK_EVERY`], not every tick.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::dungeons::{PlacedDungeon, Spot};
use crate::events::EntityId;
use crate::worlds::Biome;

/// How near a dungeon's pieces a player wakes it, in blocks (ours).
pub const WAKE_REACH: i32 = 32;

/// How long a dungeon no player is near stays awake (ours).
pub const SLEEP_AFTER: Duration = Duration::from_secs(60);

/// How often the dungeons are looked at (ours).
pub const CHECK_EVERY: Duration = Duration::from_millis(500);

/// The most mobs at a dungeon's enemy spots (ours; a world keeps [`crate::mobs::MAX_WORLD_MOBS`]).
pub const RUN_ENEMIES: usize = 8;

/// The most elites at a dungeon's other quest spots (ours).
pub const RUN_ELITES: usize = 2;

/// The most completion portals a cleared dungeon shows (ours; S1's lair showed 2, OBSERVED).
pub const RUN_PORTALS: usize = 2;

/// A chest's health: the hits it takes (FACT, its prefab's stat 2 is 3; OBSERVED, S1's chest
/// spawned with health 3 and broke at the third hit). Its prefab's own current health is -1, so a
/// spawn without one shows a dead chest, which the client does not draw (FACT, the prefab's 0x02
/// field 22; OBSERVED on rig 2, 2026-10-27).
pub const CHEST_HEALTH: u8 = 3;

/// How long after its last hit a broken chest goes (OBSERVED: 74 ms in S1).
pub const BREAK_REMOVAL: Duration = Duration::from_millis(80);

/// How near a completion portal a player uses it, in blocks (ours: the reach of a loot cube,
/// [`crate::loot::LOOT_REACH`], as both answer the Loot key).
pub const PORTAL_REACH: f32 = 6.0;

/// The most teleporter pairs a dungeon shows (ours).
pub const MAX_TELEPORTERS: usize = 4;

/// How long after their births a dungeon's mobs are activated (OBSERVED: 40 ms after `!spawn`'s
/// official births, docs/flows.md section 4).
pub const ACTIVATE_AFTER: Duration = Duration::from_millis(40);

/// A cleared dungeon's prop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Prop {
    /// The boss's chest, of the dungeon's biome (`gameplay/chest_quest_standard_small`, as S1's
    /// lair left, OBSERVED).
    Chest(Biome),
    /// The completion portal (`portal_questcompleted`, OBSERVED).
    Completion,
    /// One end of a teleporter pair (`portal_dungeonbasic`, FACT: the install's dungeon portal).
    Teleporter,
}

/// The boss of a dungeon of `biome`: a name of troved's mob table (ours: a `_boss` prefab of the
/// install whose name fits the biome, docs/research/w3-world-data-and-content.md section 7).
#[must_use]
pub const fn boss_kind(biome: Biome) -> &'static str {
    match biome {
        Biome::Highlands | Biome::Sea => "boss_highlands",
        Biome::Peaceful => "boss_peaceful",
        Biome::Undead => "boss_undead",
        Biome::Fae => "boss_fae",
        Biome::Frontier => "boss_frontier",
        Biome::Tundra => "boss_tundra",
        Biome::Candy => "boss_candy",
        Biome::Dragon => "boss_dragon",
        Biome::Radiant => "boss_radiant",
        Biome::Dino => "boss_dino",
        Biome::Giantlands => "boss_giantlands",
    }
}

/// The mobs of a dungeon of `biome`: a name of troved's mob table (ours, until the spawner of
/// step W12 brings each biome's own).
#[must_use]
pub const fn enemy_kind(biome: Biome) -> &'static str {
    match biome {
        Biome::Fae => "fae",
        _ => "spider",
    }
}

/// Every kind [`boss_kind`] and [`enemy_kind`] name.
pub fn kinds() -> BTreeSet<&'static str> {
    Biome::ALL
        .into_iter()
        .flat_map(|biome| [boss_kind(biome), enemy_kind(biome)])
        .collect()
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
    /// The roster of `dungeon` (module docs).
    #[must_use]
    pub fn of(dungeon: &PlacedDungeon) -> Self {
        let spots = dungeon.spots();
        let of = |spot: Spot| -> Vec<[i32; 3]> {
            spots
                .iter()
                .filter(|(s, _)| *s == spot)
                .map(|&(_, at)| at)
                .collect()
        };
        let mut quests = of(Spot::Quest);
        let boss = match of(Spot::Boss).first() {
            Some(&boss) => Some(boss),
            None if quests.is_empty() => None,
            None => Some(quests.remove(0)),
        };
        quests.truncate(RUN_ELITES);
        let all = of(Spot::Enemy);
        // Spread over the dungeon's spots in their order.
        let n = all.len().min(RUN_ENEMIES);
        let enemies = (0..n).map(|i| all[i * all.len() / n]).collect();
        let mut completions = of(Spot::Completion);
        completions.truncate(RUN_PORTALS);
        let mut ends = of(Spot::Teleporter);
        ends.sort_by_key(|at| (std::cmp::Reverse(at[1]), at[0], at[2]));
        let teleporters = ends
            .as_chunks::<2>()
            .0
            .iter()
            .take(MAX_TELEPORTERS)
            .map(|&[a, b]| (a, b))
            .collect();
        Self {
            boss,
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
    pub(crate) biome: Biome,
    /// Its boss while it lives.
    pub(crate) boss: Option<EntityId>,
    /// Its mobs, the boss among them.
    pub(crate) mobs: Vec<EntityId>,
    /// Its props.
    pub(crate) props: Vec<RunProp>,
    /// Since when no player has been near it.
    pub(crate) quiet_since: Option<Instant>,
}

/// A cleared dungeon's prop as it stands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RunProp {
    pub(crate) entity: EntityId,
    pub(crate) prop: Prop,
    pub(crate) position: [f32; 3],
    /// A chest's hits left ([`CHEST_HEALTH`]); 0 for a portal.
    pub(crate) health: u8,
    /// Where a teleporter takes a player: its partner's spot.
    pub(crate) partner: Option<[f32; 3]>,
}

impl RunProp {
    pub(crate) fn new(entity: EntityId, prop: Prop, position: [f32; 3]) -> Self {
        let health = match prop {
            Prop::Chest(_) => CHEST_HEALTH,
            Prop::Completion | Prop::Teleporter => 0,
        };
        Self {
            entity,
            prop,
            position,
            health,
            partner: None,
        }
    }

    /// What a player who comes is shown.
    pub(crate) fn shown(&self) -> crate::events::WorldEvent {
        crate::events::WorldEvent::PropSpawned {
            entity: self.entity,
            prop: self.prop,
            position: self.position,
            health: self.health,
        }
    }
}

/// The woken dungeons of a world, by the cell of their root's plug, and those cleared.
#[derive(Debug, Default)]
pub(crate) struct Runs {
    pub(crate) runs: BTreeMap<[i32; 3], Run>,
    pub(crate) cleared: BTreeSet<[i32; 3]>,
    pub(crate) next_check: Option<Instant>,
    /// The activations due of the mobs woken, and when.
    pub(crate) activations: Vec<(Instant, EntityId)>,
    /// The mobs that died and went since the dungeons were last looked at, and where.
    pub(crate) fallen: Vec<(EntityId, [f32; 3])>,
    /// The chests broken and when they go, and where they stood.
    pub(crate) broken: Vec<(Instant, EntityId, [f32; 3])>,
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
            skipped: Vec::new(),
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
        let roster = Roster::of(&dungeon(&tags));
        assert_eq!(roster.boss, Some([100, 71, -50]));
        assert_eq!(roster.elites, [[101, 71, -50], [102, 71, -50]]);
        assert_eq!(roster.enemies.len(), RUN_ENEMIES);
        assert_eq!(roster.enemies[0], [90, 71, -43]);
        assert_eq!(roster.enemies[1], [92, 71, -43]);
        assert_eq!(roster.completions, [[105, 71, -50]]);
        // A lair's boss is its first quest spot.
        let roster = Roster::of(&dungeon(&[(3, [1, 1, 1]), (3, [2, 1, 1]), (1, [0, 1, 4])]));
        assert_eq!(roster.boss, Some([101, 71, -49]));
        assert_eq!(roster.elites, [[102, 71, -49]]);
        assert_eq!(roster.enemies, [[100, 71, -46]]);
        // None: no boss.
        assert_eq!(Roster::of(&dungeon(&[(1, [0, 1, 0])])).boss, None);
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
        let roster = Roster::of(&dungeon(&tags));
        assert_eq!(
            roster.teleporters,
            [
                ([101, 90, -50], [103, 79, -50]),
                ([105, 75, -50], [100, 71, -50])
            ]
        );
    }

    #[test]
    fn every_biome_has_a_boss_and_a_mob() {
        for biome in Biome::ALL {
            assert!(boss_kind(biome).starts_with("boss_"));
            assert!(!enemy_kind(biome).is_empty());
        }
        assert!(kinds().contains("spider"));
        assert_eq!(stand([1, 2, -3]), [1.5, 2.0, -2.5]);
    }
}

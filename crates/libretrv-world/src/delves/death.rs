//! A death in a delve (D3c; plan D3c "Death", gap-1-10 §3; no death in the capture, so ours
//! where the install's facts stop).
//!
//! - The dead leave trvd's `player_tombstone` (`Sim::fell`), its 0xCE an epitaph ([`epitaph`],
//!   which trvd's host writes into the spawn): `$Delve_EpitaphTitle` with the player's name, and
//!   in a boss fight `$Delve_EpitaphLair` with the boss's name, killed by a mob
//!   `$Delve_EpitaphMonsterName` with its name, else `$Delve_EpitaphPath` with the tier's. Allies
//!   revive it as anywhere (`crate::revive`).
//! - The respawn gate (0x36) holds for run.yaml's `gate_s` (the respawn controller's 0x3b8 s1 f1,
//!   5 s; `gate`, `Instance::respawn_waits`); when it opens the player comes back on its own
//!   (`tick`), at the forward-most cleared room of the tier it died in, else that tier's start
//!   block (`respawn_point`), never the controller's s0 f3. The controller never changes, and
//!   the one-shot death save is trvd's own.
//! - Its presence stops at its death (`presence::died`).

use std::time::{Duration, Instant};

use serde::Deserialize;

use super::DelveData;
use super::lair::LairPhase;
use super::types::region_of;
use crate::Position;
use crate::events::{EntityId, Outgoing, SessionId};
use crate::instance::Instance;

/// run.yaml `death` (its comments give each value's source).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeathData {
    /// How long the respawn gate holds after a death.
    pub gate_s: f64,
    /// The tombstone's keys.
    pub epitaph: EpitaphKeys,
}

/// run.yaml `death.epitaph`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct EpitaphKeys {
    pub title: String,
    pub lair: String,
    pub monster: String,
    pub path: String,
}

/// A tombstone's 0xCE: its title's key (its argument the player's name, the host's) and its
/// text, a key and its argument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Epitaph {
    /// f0's key.
    pub title: String,
    /// f1's key.
    pub key: String,
    /// f1's argument: a name key.
    pub arg: String,
}

fn data() -> &'static DeathData {
    &DelveData::builtin().run.death
}

/// How long a delve's dead wait to come back; `None` outside a delve.
pub(crate) fn gate(instance: &Instance) -> Option<Duration> {
    instance.delve()?;
    Some(Duration::from_secs_f64(data().gate_s))
}

/// The epitaph of the tombstone the player `victim` left, killed by `killer` (module docs);
/// `None` outside a delve or for no player.
#[must_use]
pub fn epitaph(instance: &Instance, victim: EntityId, killer: EntityId) -> Option<Epitaph> {
    let delve = instance.delve()?;
    let keys = &data().epitaph;
    let (_, player) = instance.sim.player_of(victim)?;
    let n = region_of(player.position.x);
    let content = instance.content();
    let named = |prefab: Option<&libretrv_content::tables::Prefab>| {
        (prefab.and_then(|prefab| prefab.name.clone())).filter(|name| !name.is_empty())
    };
    let fighting = (delve.lair.tiers.get(&n)).is_some_and(|tier| tier.phase == LairPhase::Boss);
    let plan = delve.plans.made(n);
    let (key, arg) = if fighting {
        let boss = super::lair::boss_of(instance, n).and_then(|boss| instance.sim.prefab_of(boss));
        let tail = plan.map_or_else(String::new, |plan| plan.boss_prefab.clone());
        let path = format!("npc/delve/boss/{tail}");
        let name = named(boss).or_else(|| named(content.prefabs.get(&path)));
        let lair = &DelveData::builtin().lair.controller;
        let fallback = || format!("{}{}", lair.name_prefix, tail.replace('/', "_"));
        (&keys.lair, name.unwrap_or_else(fallback))
    } else if let Some(name) =
        named(instance.sim.prefab_of(killer)).filter(|_| instance.sim.player_of(killer).is_none())
    {
        (&keys.monster, name)
    } else {
        let tier = plan.map(|plan| format!("$DelveTier_{}", plan.biome));
        let name = tier.unwrap_or_else(|| delve.service().state().scalars.tier_name.clone());
        (&keys.path, name)
    };
    Some(Epitaph {
        title: keys.title.clone(),
        key: key.clone(),
        arg,
    })
}

/// Where `session`'s dead player comes back (module docs): the tag-15 cell of the forward-most
/// cleared room of the tier it died in, else that tier's start block's, + the checkpoint's arrival
/// offset; `None` outside a delve or with neither, the world's own then.
pub(crate) fn respawn_point(instance: &Instance, session: SessionId) -> Option<Position> {
    let delve = instance.delve()?;
    let player = instance.sim.players.get(&session)?;
    let n = region_of(player.position.x);
    let cleared = (delve.path.tiers.get(&n))
        .and_then(|tier| tier.rooms.iter().rev().find(|room| room.cleared))
        .map(|room| room.point);
    let start =
        || super::timers::ground_index(instance, n).map(|index| index.start.block.room_point);
    let cell = cleared.or_else(start)?;
    let offset = DelveData::builtin().path.checkpoint.arrive;
    let [x, y, z] = [0, 1, 2].map(|i| cell[i] as f32 + offset[i]);
    Some(Position::new(x, y, z))
}

/// The death's part of the tick at `now`: each dead player whose gate opened comes back on its
/// own (module docs).
pub(crate) fn tick(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    let open: Vec<SessionId> = (instance.sim.players.iter())
        .filter(|(_, player)| {
            (player.death.as_ref()).is_some_and(|death| death.allowed && !death.asked)
        })
        .map(|(&session, _)| session)
        .collect();
    let mut events = Vec::new();
    for session in open {
        events.extend(instance.respawn(session, now).unwrap_or_default());
    }
    events
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use libretrv_store::{AccountId, Store, WorldId, WorldKind};

    use super::*;
    use crate::delves::events::DelveEvent;
    use crate::delves::ground::templates::{Class, Orient};
    use crate::delves::ground::{BlockIndex, GroundIndex, LairIndex, Marker, StartIndex};
    use crate::delves::plan::{Objective, TierPlan};
    use crate::delves::refusal::Refusal;
    use crate::delves::{DelveOrder, path};
    use crate::events::WorldEvent;
    use crate::test_rig::{account, class, flat_hub, palette, registry};
    use crate::{
        BlockCatalog, ClassCatalog, PlayerSeed, Registry, WorldContent, WorldFactory, WorldSpec,
    };

    const ALICE: SessionId = SessionId(1);
    const BOB: SessionId = SessionId(2);
    const CAROL: SessionId = SessionId(3);
    /// The path rooms' tag-15 cells, k 0 to 2.
    const ROOMS: [[i32; 3]; 3] = [[100, 32, 600], [164, 32, 600], [228, 32, 600]];

    /// A depth-23 delve's world on flat ground for three members, alice and bob in it.
    fn world() -> (Store, Registry, WorldId, Vec<AccountId>) {
        let mut store = Store::open_in_memory().unwrap();
        let blocks = BlockCatalog::from_palette(&palette()).unwrap();
        let classes = ClassCatalog::from_classes(&[class("knight")]).unwrap();
        let content = Arc::new(WorldContent::new(blocks, classes));
        let flat = flat_hub(&content.blocks);
        let factory = move |spec: &WorldSpec<'_>| {
            flat.setup(&WorldSpec {
                kind: WorldKind::Hub,
                ..*spec
            })
        };
        let mut registry = registry(content, factory);
        let members: Vec<_> = (1..=3).map(|n| account(&mut store, n)).collect();
        let mut order = DelveOrder::private(&DelveData::builtin().world, 23, members.clone());
        order.forced.clear();
        let world = (registry.open_delve(&mut store, &order, 7, (0.0, 1_000))).unwrap();
        for (session, member) in [(ALICE, members[0]), (BOB, members[1])] {
            (registry.join(&mut store, world, session, PlayerSeed::new(member))).unwrap();
            let instance = registry.instance_mut(world).unwrap();
            let player = instance.sim.players.get_mut(&session).unwrap();
            player.position = Position::new(300.0, 32.0, 600.0);
        }
        let instance = registry.instance_mut(world).unwrap();
        let service = instance.delve.as_mut().unwrap().service_mut();
        service.set_entity(EntityId(41));
        let _ = service.take_deltas();
        (store, registry, world, members)
    }

    /// Region 0's ground by hand: three path rooms at [`ROOMS`], the lair beyond.
    fn ground() -> GroundIndex {
        let block = |room: Option<u32>, point: [i32; 3]| BlockIndex {
            room,
            cell: [0; 3],
            family: String::new(),
            class: Class::Other,
            orient: Orient::ALL[0],
            inward: None,
            out: None,
            value: 0,
            bounds: (point.map(|v| v - 32), point.map(|v| v + 31)),
            room_point: point,
            slots: Vec::new(),
            anchors: Vec::new(),
            homes: Vec::new(),
        };
        let lair = [600, 32, 600];
        GroundIndex {
            region: 0,
            depth: 23,
            marker: Marker::default(),
            start: StartIndex {
                block: block(None, [40, 32, 600]),
                checkpoint: None,
                slots: Vec::new(),
                creature_signs: Vec::new(),
                other_signs: Vec::new(),
            },
            blocks: (ROOMS.iter().enumerate())
                .map(|(k, &point)| block(Some(23 * 256 + k as u32), point))
                .collect(),
            lair: LairIndex {
                block: block(Some(23 * 256 + 12), lair),
                p: lair,
                floating: None,
                respawn: lair,
                deltaliths: Vec::new(),
                trophy: None,
                centre: [0.0; 3],
            },
        }
    }

    /// Tier 0's plan by hand: no creatures, the fae queen, no mods.
    fn plan() -> TierPlan {
        TierPlan {
            n: 0,
            depth: 23,
            level: 1,
            vault: false,
            biome: "Graveyard".to_owned(),
            types: Vec::new(),
            rooms: Vec::new(),
            objective: Objective::Checkpoints(12),
            boss: String::new(),
            boss_prefab: "fae_wildfae_queen".to_owned(),
            boss_mods: Vec::new(),
            lair_mod: None,
            path_mod: None,
            mutator: None,
            forced: Vec::new(),
            expired: Vec::new(),
        }
    }

    fn told(events: &[Outgoing], session: SessionId) -> Vec<&WorldEvent> {
        (events.iter())
            .filter(|out| out.to == session)
            .map(|out| &out.event)
            .collect()
    }

    /// The shutdown lines among `events` to `session`.
    fn lines(events: &[Outgoing], session: SessionId) -> Vec<(String, Vec<String>)> {
        let lines = told(events, session)
            .into_iter()
            .filter_map(|event| match event {
                WorldEvent::Delve(DelveEvent::Info { key, args })
                    if key.contains("TierShutdown") =>
                {
                    Some((key.clone(), args.clone()))
                }
                _ => None,
            });
        lines.collect()
    }

    fn line(key: &str, args: &[&str]) -> (String, Vec<String>) {
        let args = args.iter().map(|arg| (*arg).to_owned()).collect();
        (format!("$Delve_TierShutdown_{key}"), args)
    }

    /// The seconds to f13 at `now`.
    fn left(registry: &Registry, world: WorldId, now: Instant) -> f64 {
        let delve = registry.delve(world).unwrap();
        delve.service().state().scalars.shutdown - path::world_s(delve, now)
    }

    fn set_shutdown(registry: &mut Registry, world: WorldId, at: f64) {
        let delve = registry.delve_mut(world).unwrap();
        delve.service_mut().state_mut().scalars.shutdown = at;
    }

    /// Plan D3c test 1. A death leaves a tombstone whose epitaph names the tier (the boss in a
    /// fight); the gate holds 5 s, then the player comes back on its own at the forward-most
    /// cleared room's cell. The shutdown's lines on a fast clock: a late joiner's exact remainder,
    /// each point's line on its first heartbeat (one line when a beat passes several, plain while
    /// the path runs, unstoppable after), then at f13 the close and every player's transfer.
    #[test]
    fn a_delve_death_waits_its_gate_and_the_world_shuts_down_with_its_lines() {
        let (mut store, mut registry, world, members) = world();
        let mut now = Instant::now();
        let instance = registry.instance_mut(world).unwrap();
        let _ = path::begin(instance, &plan(), &ground(), now);
        let delve = instance.delve.as_mut().unwrap();
        let rooms = &mut delve.path.tiers.get_mut(&0).unwrap().rooms;
        (rooms[0].cleared, rooms[1].cleared) = (true, true);

        // The death: a tombstone, the tier's epitaph, the boss's in a fight.
        let alice = instance.sim.players[&ALICE].entity;
        let died_at = now;
        let events = instance.sim.fall_out(ALICE, now);
        let stone = events.iter().find_map(|out| match &out.event {
            WorldEvent::PlayerDied {
                victim, tombstone, ..
            } if *victim == alice => *tombstone,
            _ => None,
        });
        assert!(stone.is_some(), "{events:#?}");
        let keys = &data().epitaph;
        let epitaph = |instance: &Instance| super::epitaph(instance, alice, EntityId(0)).unwrap();
        let want = Epitaph {
            title: keys.title.clone(),
            key: keys.path.clone(),
            arg: "$DelveTier_Graveyard".to_owned(),
        };
        assert_eq!(epitaph(instance), want);
        fn lair(instance: &mut Instance) -> &mut LairPhase {
            let delve = instance.delve.as_mut().unwrap();
            &mut delve.lair.tiers.get_mut(&0).unwrap().phase
        }
        let was = std::mem::replace(lair(instance), LairPhase::Boss);
        let fight = epitaph(instance);
        assert_eq!(fight.key, keys.lair);
        assert_eq!(fight.arg, "$npc_delve_boss_fae_wildfae_queen");
        *lair(instance) = was;

        // The gate: held at once, 5 s, then the player back at room 1's cell.
        let arrive = DelveData::builtin().path.checkpoint.arrive;
        let room = ROOMS[1].map(|v| v as f32);
        let want = Position::new(
            room[0] + arrive[0],
            room[1] + arrive[1],
            room[2] + arrive[2],
        );
        let mut held = false;
        let spawn = loop {
            now += Duration::from_millis(40);
            let events = registry.tick(now);
            let alice_told = told(&events, ALICE);
            held |= (alice_told.iter()).any(
                |event| matches!(event, WorldEvent::RespawnHeld { entity } if *entity == alice),
            );
            let back = alice_told.iter().find_map(|event| match event {
                WorldEvent::PlayerRespawned { entity, spawn, .. } if *entity == alice => {
                    Some(*spawn)
                }
                _ => None,
            });
            if let Some(spawn) = back {
                break spawn;
            }
            assert!(now - died_at < Duration::from_millis(5_200), "not back");
        };
        assert!(held);
        assert!(now - died_at >= Duration::from_secs(5));
        assert_eq!(spawn, want);

        // A late joiner: the exact remainder, in minutes and seconds.
        let world_s = path::world_s(registry.delve(world).unwrap(), Instant::now());
        set_shutdown(&mut registry, world, world_s + 125.0);
        let events =
            (registry.join(&mut store, world, CAROL, PlayerSeed::new(members[2]))).unwrap();
        assert_eq!(
            lines(&events, CAROL),
            [line("InMinutesAndSeconds", &["2", "5"])]
        );
        assert!(lines(&events, ALICE).is_empty());

        // Each point on its first heartbeat, plain while the path runs.
        let at = path::world_s(registry.delve(world).unwrap(), now) + 900.5;
        set_shutdown(&mut registry, world, at);
        let mut first = Vec::new();
        while first.is_empty() {
            now += Duration::from_millis(40);
            let events = registry.tick(now);
            first = lines(&events, BOB);
            assert!(left(&registry, world, now) > 898.0, "no line at 900");
        }
        assert_eq!(first, [line("InMinutes", &["15"])]);
        now += Duration::from_secs(300);
        let events = registry.tick(now);
        for session in [ALICE, BOB, CAROL] {
            assert_eq!(lines(&events, session), [line("InMinutes", &["10"])]);
        }
        // Past 300, 120 and 60 in one beat, the path over: one unstoppable line.
        let delve = registry.delve_mut(world).unwrap();
        delve.service_mut().state_mut().scalars.path_phase = false;
        now += Duration::from_secs_f64(left(&registry, world, now) - 59.5);
        let events = registry.tick(now);
        assert_eq!(
            lines(&events, CAROL),
            [line("unstoppable_InMinutes", &["1"])]
        );
        let events = registry.tick(now + Duration::from_millis(40));
        assert!(lines(&events, CAROL).is_empty());

        // At f13: closed, and everyone sent to the hub once.
        now += Duration::from_secs_f64(left(&registry, world, now) + 0.5);
        let events = registry.tick(now);
        for session in [ALICE, BOB, CAROL] {
            let gone = told(&events, session).into_iter().filter(|event| {
                matches!(event, WorldEvent::Delve(DelveEvent::Transfer { to: None }))
            });
            assert_eq!(gone.count(), 1, "{session:?}");
        }
        let delve = registry.delve(world).unwrap();
        assert!(delve.closed());
        assert_eq!(delve.admits(members[0]), Err(Refusal::Closed));
        now += Duration::from_secs(2);
        let events = registry.tick(now);
        assert!(
            !events
                .iter()
                .any(|out| { matches!(out.event, WorldEvent::Delve(DelveEvent::Transfer { .. })) })
        );
    }
}

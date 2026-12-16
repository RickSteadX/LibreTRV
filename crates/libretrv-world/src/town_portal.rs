//! The Origin Portal Potion's portals ("Creates a portal on impact which leads to the starting
//! point of the world", FACT, its text).
//!
//! The potion (`townportal`, `townportal_tutorial`) is a thrower: its `townportal_projectile` flies
//! on the engine and its impact spawns `townportal_spawn`, which holds the town portal component
//! 0xB0 ([`libretrv_content::tables::TOWN_PORTAL_COMPONENT`]). The authority then opens a pair of
//! portals and takes the entity away (FACT `FUN_140793790`; OBSERVED na, 6 uses: `townportal_spawn`
//! born with the projectile, gone 80 ms later as the way out was born, the way back the next id):
//!
//! - **The way out** is [`PORTAL_PREFAB`] on the floor centre of the spawn's cell, or of its
//!   thrower's where that cell is not air (FACT `FUN_1407936b0` falls back to the owner's
//!   position; the test of the cell ours), its owner and the owner's name in its 0xAA s1.2 and s1.3
//!   (OBSERVED: the thrower's id and a name-length pseudonym), shown to every player of the world.
//!   It leads to the world's starting point.
//! - **The way back** is a second [`PORTAL_PREFAB`] at the starting point, with the same owner and
//!   name, which leads to the way out (OBSERVED na: shown as its thrower arrived at the start, 4
//!   of 4, three times at the tutorial's (64.5, 90, -71.5) and once at an adventure world's, its
//!   owner-only 0xAA s1.0 the impact spawn's position; a stranger's pair shown to the others at
//!   once without s1.0). Nobody took one in the captures: ours that it leads to the way out's
//!   floor centre, a place to stand in the impact's cell, and its s1.0, an owner-only field, is
//!   left out for everyone, as the strangers saw it.
//! - Both stand for the 0xB0's f0 seconds (90 on the potion's), then go together (INFERRED: the
//!   seconds the authority passes with the portal; ours that they go then).
//! - **Their use**: a begin on either from any player in the world is answered by `TeleportTo`
//!   where it leads (OBSERVED for the way out, 3 of 3, nothing else answered), with the columns
//!   there at once as every teleport's.
//! - **The starting point**: in the tutorial world [`TUTORIAL_ORIGIN`] (OBSERVED, 3 of 3), on the
//!   start village's floor, which stands at the official height (data/shapes/peaceful.yaml, the
//!   start zone's plateau); in any other where players appear ([`Instance::spawn`]; ours).
//!
//! The bottle worlds' potions (`item/bottleworld/*`: the Potion of Learning, the Fae Wilds in a
//! Bottle of ranks 5 to 5++, the Saminator's) are throwers too, but their impact spawn is the
//! portal itself (FACT: `abilities/bottleworld/*_spawn` hold 0x134, interactive 0x68 and the
//! portal's look, and no 0xB0): it stands where it was born for its 0x134's seconds (600, or 60 for
//! the Potion of Learning; a 0x142 life first, the Saminator's 65), and a begin on it from any
//! player of the world goes where its 0x134 leads ([`crate::Registry::opened_portal`]; the world
//! host routes it as a placed portal of that data, INFERRED: no capture holds one). One that names
//! an event's world ([`EVENT_WORLD`], the Saminator's) leads nowhere: trvd serves none (ours).

use std::time::{Duration, Instant};

use libretrv_store::WorldKind;

use crate::events::{EntityId, Outgoing, WorldEvent};
use crate::geom::BlockPos;
use crate::instance::Instance;

/// The portal the town portal opens (OBSERVED, na: `portal_01`).
pub const PORTAL_PREFAB: &str = "portal_01";

/// Where a tutorial world's portals lead (OBSERVED, na: `TeleportTo (64.5, 90, -71.5)` after each
/// of 3 portals).
pub const TUTORIAL_ORIGIN: [f32; 3] = [64.5, 90.0, -71.5];

/// How the worlds an event's portal names begin (FACT: `event_saminator`, the only one).
pub const EVENT_WORLD: &str = "event_";

/// A `townportal_spawn` born, which opens its portal at the next tick: the entity, its thrower,
/// where it stands and the portal's seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PortalDue {
    pub(crate) spawn: EntityId,
    pub(crate) owner: EntityId,
    pub(crate) at: [f32; 3],
    pub(crate) seconds: f64,
}

/// An open portal.
#[derive(Debug, Clone, PartialEq)]
struct Open {
    entity: EntityId,
    at: [f32; 3],
    to: [f32; 3],
    closes: Instant,
}

/// The open portals of one instance.
#[derive(Debug, Default)]
pub(crate) struct TownPortals {
    open: Vec<Open>,
}

impl Instance {
    /// Where the world's portals lead (module docs).
    #[must_use]
    pub fn origin(&self) -> [f32; 3] {
        if self.world().kind == WorldKind::Tutorial {
            return TUTORIAL_ORIGIN;
        }
        self.spawn().to_array()
    }

    /// Where the open portal `entity` leads; `None` for no open portal.
    #[must_use]
    pub fn town_portal_to(&self, entity: EntityId) -> Option<[f32; 3]> {
        let mut open = self.town_portals.open.iter();
        open.find(|portal| portal.entity == entity)
            .map(|portal| portal.to)
    }

    /// One tick of the portals at `now` (module docs): each pair due opens and its
    /// `townportal_spawn` goes, and each portal whose time is up closes.
    pub(crate) fn tick_town_portals(&mut self, now: Instant) -> Vec<Outgoing> {
        let mut events = Vec::new();
        let origin = self.origin();
        for due in std::mem::take(&mut self.sim.town_portals) {
            events.extend(self.sim.despawn(due.spawn));
            let cell = BlockPos::new(
                due.at[0].floor() as i32,
                due.at[1].floor() as i32,
                due.at[2].floor() as i32,
            );
            let owner = self.sim.players.values().find(|p| p.entity == due.owner);
            let cell = match owner {
                Some(owner) if !self.block_at(cell).is_air() => {
                    owner.position.block().unwrap_or(cell)
                }
                _ => cell,
            };
            let at = [cell.x as f32 + 0.5, cell.y as f32, cell.z as f32 + 0.5];
            let name = owner
                .and_then(|owner| owner.name.clone())
                .unwrap_or_default();
            let closes = now + Duration::from_secs_f64(due.seconds.max(0.0));
            // The way out, then the way back at the starting point (module docs).
            for (at, to) in [(at, origin), (origin, at)] {
                let entity = self.sim.ids.next();
                self.town_portals.open.push(Open {
                    entity,
                    at,
                    to,
                    closes,
                });
                let opened = WorldEvent::TownPortalOpened {
                    portal: entity,
                    position: at,
                    owner: due.owner,
                    name: name.clone(),
                };
                events.extend(self.to_all(&opened));
            }
        }
        let (gone, kept) = std::mem::take(&mut self.town_portals.open)
            .into_iter()
            .partition(|portal| portal.closes <= now);
        self.town_portals.open = kept;
        for portal in gone {
            let closed = WorldEvent::TownPortalClosed {
                portal: portal.entity,
                position: portal.at,
            };
            events.extend(self.to_all(&closed));
        }
        events
    }
}

impl crate::Registry {
    /// The 0x134 of the portal `subject` that `session`'s player began an interaction with, when it
    /// is an ability's portal standing in its world (a bottle world's, module docs); `None` for
    /// any other entity.
    #[must_use]
    pub fn opened_portal(
        &self,
        session: crate::SessionId,
        subject: i64,
    ) -> Option<libretrv_content::tables::PlacedPortal> {
        let (_, instance) = self.located(session).ok()?;
        let entity = EntityId(u64::try_from(subject).ok()?);
        // One whose seconds are up goes at the next tick.
        let open = instance.sim.prefab_of(entity)?.portal.as_deref()?;
        let event = (open.worlds.iter()).any(|world| world.starts_with(EVENT_WORLD));
        (!event).then(|| open.portal.clone())
    }

    /// Where the open portal `subject` that `session`'s player began an interaction with leads
    /// (module docs); `None` for no open portal of its world.
    #[must_use]
    pub fn town_portal_to(&self, session: crate::SessionId, subject: i64) -> Option<[f32; 3]> {
        let (_, instance) = self.located(session).ok()?;
        instance.town_portal_to(EntityId(u64::try_from(subject).ok()?))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use libretrv_content::tables::{Prefab, Prefabs, TOWN_PORTAL_COMPONENT, prefab_key};
    use libretrv_store::Store;

    use super::*;
    use crate::ability_entities::EntitySpawn;
    use crate::test_rig::{account, class, flat_hub, palette, registry, to};
    use crate::{
        BlockCatalog, ClassCatalog, PlayerSeed, SessionId, WorldContent, WorldFactory, WorldSpec,
    };

    const SPAWN: &str = "townportal_spawn";

    /// The Origin Portal Potion's impact spawn holding 0xB0: at the next tick it goes and its pair
    /// opens, shown to every player with its thrower: the way out on the impact cell's floor
    /// centre, leading to where players appear, and the way back there, leading to the way out;
    /// 90 s later both close.
    #[test]
    fn the_origin_portal_potion_opens_a_way_to_the_start_and_a_way_back() {
        let mut store = Store::open_in_memory().unwrap();
        let blocks = BlockCatalog::from_palette(&palette()).unwrap();
        let classes = ClassCatalog::from_classes(&[class("knight")]).unwrap();
        let spawn = Prefab {
            path: prefab_key(SPAWN),
            components: vec![0x2E, TOWN_PORTAL_COMPONENT],
            town_portal: Some(90.0),
            ..Prefab::default()
        };
        let content = Arc::new(
            WorldContent::new(blocks, classes).with_prefabs(Prefabs::from_prefabs([spawn])),
        );
        let mut registry = registry(Arc::clone(&content), flat_hub(&content.blocks));
        let world = registry.ensure_hub(&mut store).unwrap();
        let mut seed = |session| PlayerSeed::new(account(&mut store, session));
        let (alice, bob) = (seed(1), seed(2));
        for (session, seed) in [(1, alice), (2, bob)] {
            (registry.join(&mut store, world, SessionId(session), seed)).unwrap();
        }
        let thrower = registry.player(SessionId(1)).unwrap().entity;
        let t0 = Instant::now();
        let start = registry.instance(world).unwrap().spawn().to_array();
        let at = [start[0] + 6.3, start[1], start[2] - 2.6];
        let instance = registry.instance_mut(world).unwrap();
        let (sim, blocks) = instance.sim_and_blocks();
        let born = sim.spawn_at(&blocks, EntitySpawn::new(SPAWN, at, thrower), t0, 0);
        assert!(!born.is_empty(), "the impact spawn is shown");

        let opened = registry.tick(t0 + Duration::from_millis(40));
        let (mut portals, mut gone) = (Vec::new(), false);
        for event in to(&opened, 2) {
            match event {
                WorldEvent::TownPortalOpened {
                    portal: entity,
                    position,
                    owner,
                    ..
                } => {
                    assert_eq!(*owner, thrower);
                    portals.push((*entity, *position));
                }
                WorldEvent::AbilityEntityGone { .. } => {
                    gone = true;
                }
                _ => {}
            }
        }
        assert!(gone, "the impact spawn goes: {opened:?}");
        let [(out, out_at), (back, back_at)] = portals[..] else {
            panic!("a pair opens for Bob too: {portals:?}");
        };
        let cell = at.map(f32::floor);
        assert_eq!(out_at, [cell[0] + 0.5, cell[1], cell[2] + 0.5]);
        assert_eq!(back_at, start, "the way back stands at the start");
        let subject = |portal: EntityId| i64::try_from(portal.0).unwrap();
        assert_eq!(
            registry.town_portal_to(SessionId(2), subject(out)),
            Some(start)
        );
        assert_eq!(
            registry.town_portal_to(SessionId(2), subject(back)),
            Some(out_at)
        );
        assert_eq!(
            registry.town_portal_to(SessionId(2), subject(back) + 1),
            None
        );

        let closed = registry.tick(t0 + Duration::from_secs(91));
        let closed: Vec<_> = (to(&closed, 1).into_iter())
            .filter_map(|event| match event {
                WorldEvent::TownPortalClosed { portal, .. } => Some(*portal),
                _ => None,
            })
            .collect();
        assert_eq!(closed, [out, back], "both close together");
        for portal in [out, back] {
            assert_eq!(registry.town_portal_to(SessionId(1), subject(portal)), None);
        }
    }

    /// A Fae Wilds in a Bottle's impact spawn is its portal: it stands where it was born, any
    /// player's begin on it finds its 0x134 (an adventure portal of zone level 4), and it goes
    /// when its 600 seconds are up.
    #[test]
    fn a_bottle_worlds_portal_stands_its_seconds_and_leads_where_its_data_says() {
        use libretrv_content::tables::{ADVENTURE_PORTAL, PLACED_OBJECT_COMPONENT, PlacedPortal};
        const BOTTLE: &str = "abilities/bottleworld/faewilds01_rank5_spawn";
        let mut store = Store::open_in_memory().unwrap();
        let blocks = BlockCatalog::from_palette(&palette()).unwrap();
        let classes = ClassCatalog::from_classes(&[class("knight")]).unwrap();
        let fae = PlacedPortal {
            kind: ADVENTURE_PORTAL,
            level: 4,
            hub: -1,
            key: None,
        };
        let spawn = Prefab {
            path: prefab_key(BOTTLE),
            components: vec![0x2E, 0x68, PLACED_OBJECT_COMPONENT],
            portal: Some(Box::new(libretrv_content::tables::OpenPortal {
                portal: fae.clone(),
                seconds: Some(600.0),
                worlds: vec!["adventureportal_fae".into()],
            })),
            ..Prefab::default()
        };
        let content = Arc::new(
            WorldContent::new(blocks, classes).with_prefabs(Prefabs::from_prefabs([spawn])),
        );
        let mut registry = registry(Arc::clone(&content), flat_hub(&content.blocks));
        let world = registry.ensure_hub(&mut store).unwrap();
        let mut seed = |session| PlayerSeed::new(account(&mut store, session));
        let (alice, bob) = (seed(1), seed(2));
        for (session, seed) in [(1, alice), (2, bob)] {
            (registry.join(&mut store, world, SessionId(session), seed)).unwrap();
        }
        let thrower = registry.player(SessionId(1)).unwrap().entity;
        let t0 = Instant::now();
        let start = registry.instance(world).unwrap().spawn().to_array();
        let at = [start[0] + 4.0, start[1], start[2]];
        let instance = registry.instance_mut(world).unwrap();
        let (sim, blocks) = instance.sim_and_blocks();
        let born = sim.spawn_at(&blocks, EntitySpawn::new(BOTTLE, at, thrower), t0, 0);
        let portal = born
            .iter()
            .find_map(|told| match &told.event {
                WorldEvent::AbilityEntitySpawned(view) => Some(view.entity),
                _ => None,
            })
            .expect("the portal is shown");
        let subject = i64::try_from(portal.0).unwrap();

        registry.tick(t0 + Duration::from_secs(1));
        assert_eq!(
            registry.opened_portal(SessionId(2), subject),
            Some(fae.clone())
        );
        assert_eq!(registry.opened_portal(SessionId(2), subject + 1), None);
        registry.tick(t0 + Duration::from_secs(599));
        assert_eq!(registry.opened_portal(SessionId(1), subject), Some(fae));

        let closed = registry.tick(t0 + Duration::from_secs(601));
        let gone = to(&closed, 2).into_iter().any(
            |event| matches!(event, WorldEvent::AbilityEntityGone { entity, .. } if *entity == portal),
        );
        assert!(gone, "{closed:?}");
        assert_eq!(registry.opened_portal(SessionId(2), subject), None);
    }

    /// In the tutorial world the portals lead to the official starting point itself, on the start
    /// village's floor: the village stands at the official height (the start zone's plateau).
    #[test]
    fn a_tutorial_portal_leads_to_the_official_starting_point() {
        let mut store = Store::open_in_memory().unwrap();
        let blocks = BlockCatalog::from_palette(&palette()).unwrap();
        let classes = ClassCatalog::from_classes(&[class("knight")]).unwrap();
        let content = Arc::new(WorldContent::new(blocks, classes));
        // Flat ground for the tutorial too: where its portals lead does not read the ground.
        let flat = flat_hub(&content.blocks);
        let factory = move |spec: &WorldSpec<'_>| {
            flat.setup(&WorldSpec {
                kind: WorldKind::Adventure,
                ..*spec
            })
        };
        let mut registry = registry(content, factory);
        let world = registry.tutorial_world(&mut store, 0, 7, false).unwrap();
        let tutorial = registry.instance(world).unwrap();
        assert_eq!(tutorial.world().kind, WorldKind::Tutorial);
        assert_eq!(tutorial.origin(), TUTORIAL_ORIGIN);
    }
}

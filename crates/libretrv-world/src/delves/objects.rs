//! The castle plugins' game objects (D1c's `Dressing::objects`; rooms.yaml `objects`, which holds
//! each value's source and what stands nowhere, and why). At its tier's start each object the file
//! names stands as a delve device in its cell, at its floor's centre (the cell plus (0.5, 0, 0.5),
//! as the official server placed a crafting station, OBSERVED S1), faced as its anchor turns it
//! (`anchor_object_turns`, OBSERVED on the goldens' blueprint objects). The column view sends it
//! as its column comes into a player's view, as it does the path rooms' checkpoints (ours: no
//! capture holds a Castle Catastra tier).
//!
//! - A station ([`DeviceKind::PluginStation`]) is served by the host's crafting stations, by its
//!   prefab (trvd's `hosted_device`, as D10's lair stations are).
//! - A chest ([`DeviceKind::PluginChest`]) breaks at its prefab's MaxHealth in hits, as a dungeon
//!   chest, and pays as one of its prefab (`Registry::drop_broken_chests`).

use std::sync::Arc;

use libretrv_content::blueprint::anchor_object_turns;

use super::DelveData;
use super::devices::{DelveDevice, DeviceKind};
use super::events::{CommonPart, Part};
use super::ground::archive::ObjectRole;
use super::ground::dress::GroundObject;
use crate::ColumnTerrain;
use crate::events::EntityId;
use crate::instance::Instance;

/// A plugin object's state: none of its own.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PluginState {}

/// The parts the column view's sends of the device `entity` carry: a plugin chest's hits left in
/// 0x02 f22, without which the client takes a chest for dead (FACT, as a dungeon chest's spawn
/// carries them, trvd's `prop_spawn`). Ours: no tags, as it is no tier's objective.
pub fn view_parts(instance: &Instance, entity: EntityId) -> Vec<Part> {
    let device = instance.sim.ents.device.get(&entity);
    if device.is_none_or(|device| device.kind != DeviceKind::PluginChest) {
        return Vec::new();
    }
    let left = instance.sim.ents.vitals.get(&entity);
    (left.into_iter())
        .map(|vitals| Part::Common(CommonPart::Health(vitals.now())))
        .collect()
}

/// Tier `n`'s plugin objects stand (module docs), from the ground's dressing: nothing without
/// the ground (a hand-built tier), nor once they stand.
pub(crate) fn stand(instance: &mut Instance, n: u32) {
    let ground = (instance.column_terrain())
        .and_then(ColumnTerrain::set)
        .and_then(|set| set.beyond().delve());
    let objects = ground.and_then(|ground| Some(ground.dressing(n)?.objects.clone()));
    stand_objects(instance, n, &objects.unwrap_or_default());
}

/// `objects` stand in tier `n` (module docs), those rooms.yaml names, telling nobody: the column
/// view sends them. Nothing once the tier's stand.
pub(crate) fn stand_objects(instance: &mut Instance, n: u32, objects: &[GroundObject]) {
    let plugin = |kind| matches!(kind, DeviceKind::PluginStation | DeviceKind::PluginChest);
    if (instance.devices()).any(|(_, device)| device.tier == n && plugin(device.kind)) {
        return;
    }
    let roles = &DelveData::builtin().rooms.objects;
    let content = Arc::clone(instance.content());
    for object in objects {
        let Some(&role) = roles.get(&object.prefab) else {
            continue;
        };
        let [x, y, z] = object.at.map(|v| v as f32);
        let at = [x + 0.5, y, z + 0.5];
        let quarters = f32::from(anchor_object_turns(object.turns));
        let yaw = (-90.0 * quarters).rem_euclid(360.0);
        let (kind, vitals) = match role {
            ObjectRole::Station => (DeviceKind::PluginStation, None),
            // No hit breaks one whose prefab the table lacks, as a dungeon chest's.
            ObjectRole::Chest => {
                let hits = crate::content::whole_hits(content.prefabs.get(&object.prefab));
                let per_hit = f64::from(content.data.chest_per_hit());
                let vitals = (hits > 0).then_some((f64::from(hits), per_hit));
                (DeviceKind::PluginChest, vitals)
            }
        };
        let device = DelveDevice::new(kind, object.prefab.as_str(), n).facing(yaw);
        let id = instance.sim.ids.next();
        instance.spawn_device(id, device, at, vitals);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use libretrv_content::tables::{LootSpec, Prefab};

    use super::*;
    use crate::delves::chests::testing::{
        ALICE, BOB, CAROL, entity, given, item, put, tier, world,
    };
    use crate::delves::events::DelveEvent;
    use crate::dungeon_runs::Prop;
    use crate::events::{Outgoing, WorldEvent};
    use crate::instance::Broken;
    use crate::mobs::TICK;

    const STATION: &str = "placeable/crafting/delve/catastrophe_workbench_mini_interactive";
    const CHEST: &str = "gameplay/chest_delve_castle_catastra_small";

    /// A castle tier's plugin objects (module docs):
    /// - the workbench and the small chest stand at their cells' floor centres, faced as their
    ///   anchors turn them (0 faces 180°, 1 faces 270°), the station the host's, the chest with its
    ///   prefab's 3 hits; the keyed chest and the merchant stand nowhere; a second start adds none;
    /// - shown by the view, broken, the chest pays as a dungeon chest of its prefab: its tags' rolls
    ///   (lairchest's three warpseeds at zone 1) to each player within its f19, the breaker first,
    ///   none past it; it goes `break_removal` later, told to those shown it alone.
    #[test]
    fn a_castle_tiers_plugin_objects_stand_and_its_chest_pays_as_a_dungeon_chest() {
        let warpseed = "item/crafting/warpseed";
        let chest = Prefab {
            path: CHEST.to_owned(),
            tags: vec!["lairchest".to_owned()],
            loot: Some(LootSpec {
                count: 0.0,
                floor: 0,
                reach: 45.0,
            }),
            stats: Some(vec![0.0, 0.0, 3.0]),
            ..Prefab::default()
        };
        let (_store, mut registry, world) = world(vec![item(warpseed)], vec![chest]);
        tier(&mut registry, world, 0, (23, 1, false), [50.0, 32.0, 80.0]);
        let object = |prefab: &str, at, turns| GroundObject {
            prefab: prefab.to_owned(),
            at,
            turns,
        };
        let objects = [
            object(STATION, [60, 32, 80], 0),
            object(CHEST, [70, 32, 80], 1),
            object(
                "gameplay/chest_delve_castle_catastra_keyed",
                [80, 32, 80],
                2,
            ),
            object("npc/delve/merchant_catastrophe", [90, 32, 80], 3),
        ];
        let instance = registry.instance_mut(world).unwrap();
        stand_objects(instance, 0, &objects);
        stand_objects(instance, 0, &objects);
        let plugin = |kind| matches!(kind, DeviceKind::PluginStation | DeviceKind::PluginChest);
        let plugins = (instance.devices()).filter(|(_, device)| plugin(device.kind));
        let standing: Vec<_> = plugins
            .map(|(id, device)| {
                let ents = &instance.sim.ents;
                let hits = ents.vitals.get(&id).map(|vitals| vitals.now());
                let stands = (device.prefab.as_str(), device.yaw, ents.place[&id].at, hits);
                (id, device.kind, stands)
            })
            .collect();
        let [(_, station, stands), (chest, kind, chest_stands)] = standing.as_slice() else {
            panic!("{standing:?}");
        };
        assert!(station.hosted() && kind.breaks() && !kind.hosted());
        let at = [70.5, 32.0, 80.5];
        assert_eq!(*stands, (STATION, Some(180.0), [60.5, 32.0, 80.5], None));
        assert_eq!(*chest_stands, (CHEST, Some(270.0), at, Some(3.0)));
        let chest = *chest;
        let health = [Part::Common(CommonPart::Health(3.0))];
        let sent = crate::delves::hooks::view_parts(instance, chest, false, false);
        assert_eq!(sent, health, "its sends carry its hits");

        // Alice breaks it with bob 44 blocks off, in reach and view, and carol 96 off, in neither
        // (six columns: d² 36 over view.yaml's 29).
        let offset = |dz: f32| [at[0], at[1], at[2] + dz];
        put(&mut registry, world, ALICE, offset(1.0));
        put(&mut registry, world, BOB, offset(44.0));
        put(&mut registry, world, CAROL, offset(96.0));
        // A view pass shows it to those whose view holds its column, asleep, at the tick after.
        let t0 = Instant::now();
        let ticks = DelveData::builtin().view.pass_ticks + 1;
        let sent = (1..=ticks).flat_map(|k| registry.tick(t0 + TICK * k));
        let spawned = |out: &Outgoing| matches!(out.event, WorldEvent::Delve(DelveEvent::Spawn { entity, .. }) if entity == chest);
        let shown: Vec<_> = sent.filter(spawned).map(|out| out.to).collect();
        assert_eq!(shown, [ALICE, BOB]);
        let now = t0 + TICK * ticks;
        let instance = registry.instance_mut(world).unwrap();
        instance.sim.broken.push(Broken {
            entity: chest,
            prop: Prop::Delve(DeviceKind::PluginChest),
            by: ALICE,
            broke: now,
            at,
        });
        let paid = given(&registry.drop_broken_chests(world, now));
        let [alice, bob] = [ALICE, BOB].map(|session| entity(&registry, session));
        let three = |owner| ((owner, warpseed.to_owned()), 3);
        assert_eq!(paid, [three(alice), three(bob)].into_iter().collect());

        // It goes tuning.yaml's break_removal later, as the delve's devices go: told to those
        // shown it.
        let removal = registry.content().data.tuning().dungeons.break_removal;
        let later = registry.tick(now + removal);
        let removed = |out: &&Outgoing| matches!(out.event, WorldEvent::PropRemoved { entity, .. } if entity == chest);
        let told: Vec<_> = later.iter().filter(removed).map(|out| out.to).collect();
        assert_eq!(told, shown);
        let instance = registry.instance(world).unwrap();
        assert!(instance.delve_device(chest).is_none());
    }
}

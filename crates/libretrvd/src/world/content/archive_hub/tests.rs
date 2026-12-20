use std::sync::Arc;

use libretrv_codec::typed::Message;
use libretrv_store::WorldKind;

use super::*;
use crate::world::content::{EntryContext, HubEntry, PlayerBuilder};

fn today(live: &[&str], events: &[&str]) -> Today {
    let owned = |keys: &[&str]| keys.iter().map(|key| (*key).to_owned()).collect();
    Today {
        live: owned(live),
        events: owned(events),
        ..Today::default()
    }
}

/// The blueprints a kit's folder holds besides its plain pieces.
fn held(folder: &str) -> BTreeSet<String> {
    let names: &[&str] = match folder {
        "2020_autumn" => &[
            "hub_d_events_november2021",
            "hub_d_events_november2024",
            "hub_d_events_september2022",
            "hub_f_delves_november2023",
        ],
        "2020_winter" => &["hub_d_events_january_2024", "hub_d_events_february2025"],
        _ => &[],
    };
    names.iter().map(|name| (*name).to_owned()).collect()
}

#[test]
fn the_date_rule_picks_the_kit_and_its_dated_pieces() {
    let data = HubData::builtin();
    let plain: Vec<String> = data.plain().cloned().collect();
    assert_eq!((plain.len(), plain[4].as_str()), (10, "hub_d_events"));

    // November's event in the fall: the autumn kit, each piece's latest November.
    let kit = data.on(&today(&[], &["november"]), "fall", held).unwrap();
    assert_eq!(
        (kit.folder.as_str(), kit.ground.as_str()),
        ("2020_autumn", "default")
    );
    assert_eq!(kit.pieces[4], "hub_d_events_november2024");
    assert_eq!(kit.pieces[6], "hub_f_delves_november2023");
    let dated = kit.pieces.iter().filter(|piece| !plain.contains(piece));
    assert_eq!(dated.count(), 2);
    // The kit's own layer names its dated pieces.
    let square = &data.definition(1, &kit).scenario.zones[2];
    assert_eq!(
        square.layers[0],
        "biome/gen/fixedhub_2020_autumn_november2024"
    );

    // Renewus dresses the winter kit with its January piece; a season alone with none.
    let kit = data.on(&today(&[], &["renewus"]), "winter", held).unwrap();
    assert_eq!(
        (kit.folder.as_str(), kit.ground.as_str()),
        ("2020_winter", "winter")
    );
    assert_eq!(kit.pieces[4], "hub_d_events_january_2024");
    assert_eq!(
        data.on(&today(&[], &[]), "winter", held).unwrap().pieces,
        plain
    );

    // A live event's kit in place of its season's, on its season's ground.
    let kit = data
        .on(&today(&["shadowseve"], &["october"]), "fall", held)
        .unwrap();
    assert_eq!(kit.folder, "2020_autumn_shadowseve");
    let kit = data
        .on(&today(&["snowfest"], &["december"]), "winter", held)
        .unwrap();
    assert_eq!(
        (kit.folder.as_str(), kit.ground.as_str()),
        ("2020_winter_snowfest", "winter")
    );

    // A pinned folder: its plain pieces.
    let kit = data.pinned("2020_spring_bunfest");
    assert_eq!((kit.pieces, kit.ground.as_str()), (plain, "default"));
    assert!(data.on(&today(&[], &[]), "monsoon", held).is_err());
}

#[test]
fn every_kit_has_its_zones_and_the_definition_reads_back() {
    let data = HubData::builtin();
    let kits =
        (data.seasons.values().map(|row| &row.kit)).chain(data.events.values().map(|e| &e.kit));
    for kit in kits {
        let zones = data
            .zones
            .get(kit)
            .unwrap_or_else(|| panic!("no zones for {kit}"));
        let definition = data.definition(77, &data.pinned(kit));
        let read = crate::reading::parse_world_data(&protocol::world_data(&definition))
            .unwrap_or_else(|| panic!("{kit}'s definition does not read"));
        assert_eq!(read, definition, "{kit}");
        let keys: Vec<&str> = read
            .scenario
            .zones
            .iter()
            .map(|zone| zone.key.as_str())
            .collect();
        let rows: Vec<&str> = zones.iter().map(|zone| zone.key.as_str()).collect();
        assert_eq!(keys, rows, "{kit}");
        assert_eq!(
            (read.scenario.mode, read.spawn),
            (data.world.mode, data.world.spawn)
        );
    }
}

#[test]
fn the_built_entry_serves_as_a_captured_one() {
    let data = HubData::builtin();
    let origins = [[48, 48], [48, 64], [64, 48], [64, 64], [112, 112]];
    let winter = data.pinned("2020_winter");
    let (content, off) = entry_content(data, &winter, &origins, None).unwrap();
    // Without the install the custom heads are the schema's defaults too.
    assert_eq!(off.len(), 5, "{off:?}");
    let entry = HubEntry::new(&content, Arc::new(PlayerBuilder::synthetic()), Some(0)).unwrap();

    let services: Vec<(u64, Option<&str>)> = (entry.services())
        .map(|service| (service.id, service.name.as_deref()))
        .collect();
    let rows: Vec<(u64, Option<&str>)> = (data.services.iter())
        .map(|row| (row.id, row.name.as_deref()))
        .collect();
    assert_eq!((services.len(), &services), (28, &rows));
    assert_eq!(entry.respawn_point(), Some([63.0, -1.0, 64.0]));
    assert!(entry.permission().is_some());
    assert!(entry.item_limits().is_empty());
    assert_eq!(entry.spawn_burst().count(), 0);

    let at = EntryContext::new(5, "hub", WorldKind::Hub, 7, 9, 1_234, [63, 85, 64]);
    // The manifest, nearest the spawn's column first, and a stub for each column.
    let map = entry.map_data_messages(&at);
    let manifest = wire::MapdataColumnManifest::from_raw(&map[0]).unwrap();
    let listed: Vec<[i32; 2]> = (manifest.columns.iter())
        .map(|column| [column.x.unwrap_or(0), column.z.unwrap_or(0)])
        .collect();
    assert_eq!(listed, [[48, 64], [48, 48], [64, 64], [64, 48], [112, 112]]);
    let stubs: Vec<[i32; 2]> = (map[1..].iter())
        .filter_map(crate::world::columns::stub_origin)
        .collect();
    assert_eq!(stubs, listed);
    // WORLD_DATA is the hub's definition under the world's id as the wire carries it.
    let world = entry.world_data_messages(&at);
    let read = crate::reading::parse_world_data(&world[0]).expect("a world definition");
    assert_eq!(read, data.definition(protocol::wire_world_id(5), &winter));
    // The services, then the own line with the player's entity.
    let loaded = entry.player_loaded_messages(&at);
    let sent = |type_id| loaded.iter().filter(|m| m.type_id == type_id).count();
    assert_eq!(sent(wire::WorldServiceState::TYPE_ID), 28);
    let own = loaded
        .iter()
        .find(|m| m.type_id == wire::WorldLocalPlayerLoaded::TYPE_ID);
    let own = own
        .and_then(|m| m.field(0))
        .and_then(|field| field.value.as_int());
    assert_eq!(own, Some(1_234));
}

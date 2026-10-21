//! The generic profile on the real files: the shared hub entry (`troveps-world-entry/2`) and the
//! profile template (`troveps-profile-template/1`) that `trovecap profile-template` wrote load,
//! go together, and render an own entity for a made-up player that frames and parses with
//! trove-content, with the player's id, name, class, position and fresh ability ids in it.
//!
//! With the stub file `trovecap entity-census` wrote, the template also renders the entity the
//! other players get of a made-up player (docs/showcase.md, P4).
//!
//! The files are derived from the owner's profile and from captures, and stay outside the
//! repository: the tests run only when `TROVEPS_PRIVATE_TEMPLATE` and `TROVEPS_PRIVATE_SHARED`
//! (the own entity) or `TROVEPS_PRIVATE_STUBS` (the others' view) name them, read them in place and
//! print counts, component types and sizes only. Their assertions name no value from the files.
//! Without the variables they print a note and skip.

use std::collections::HashSet;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value as Json;
use trove_codec::generated::p1_103_455 as wire;
use trove_codec::typed::Message;
use trove_content::binfab::{self, Entity, Pointer, Value};
use trove_store::WorldKind;
use troved::world::content::{
    AssembledEntryContent, CapturedEntryContent, ComponentStubs, OtherView, OwnIds, PlayerProfile,
    ProfileTemplate, STRANGER_FIELDS,
};
use troved::{EntryContext, WorldEntryContent};

/// The template's captured own id and the ids of its embedded entities, read from the file.
fn template_ids(path: &PathBuf) -> (u64, HashSet<i64>) {
    let file = std::fs::File::open(path).expect("the template opens");
    let mut own = 0;
    let mut ids = HashSet::new();
    for line in BufReader::new(file).lines() {
        let record: Json = serde_json::from_str(&line.expect("a line")).expect("a JSON record");
        match record.get("type").and_then(Json::as_str) {
            Some("meta") => own = record["own_entity"].as_u64().expect("an own entity id"),
            Some("component") => ids.extend(
                record["pointer_ids"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Json::as_i64),
            ),
            _ => {}
        }
    }
    (own, ids)
}

/// A complete parse that writes back to the same bytes.
fn parses(body: &[u8]) -> Option<binfab::Document<'_>> {
    let doc = binfab::parse_sections(body);
    (doc.is_complete() && binfab::encode_document(&doc) == body).then_some(doc)
}

/// What a walk of an entity's components found.
#[derive(Default)]
struct Walk {
    /// Embedded entities' ids, depth first.
    embedded: Vec<i64>,
    /// Numbers (raw, zigzag-decoded, signed or eight-byte) that equal one of `needles`.
    numbers_matching: usize,
    /// Component bodies that do not parse completely.
    unparsed: usize,
}

fn walk_value(value: &Value<'_>, needles: &HashSet<i64>, walk: &mut Walk, depth: usize) {
    let hit = |n: i64| needles.contains(&n);
    match value {
        Value::Varint(v) => {
            if i64::try_from(*v).is_ok_and(hit) || hit(trove_content::varint::unzigzag(*v)) {
                walk.numbers_matching += 1;
            }
        }
        Value::Signed(v) if hit(*v) => walk.numbers_matching += 1,
        Value::Fixed64(v) if i64::try_from(*v).is_ok_and(hit) => walk.numbers_matching += 1,
        Value::FixedArray { items, .. } | Value::Vector { items, .. } => {
            for item in items {
                walk_value(item, needles, walk, depth);
            }
        }
        Value::Tagged { object, .. } | Value::Object(object) => {
            for field in &object.fields {
                walk_value(&field.value, needles, walk, depth);
            }
        }
        Value::Sections(sections) => {
            for field in sections.iter().flat_map(|s| &s.fields) {
                walk_value(&field.value, needles, walk, depth);
            }
        }
        Value::Map { entries, .. } | Value::IntMap { entries, .. } => {
            for (_, item) in entries {
                walk_value(item, needles, walk, depth);
            }
        }
        Value::StringMap { entries, .. } => {
            for (_, item) in entries {
                walk_value(item, needles, walk, depth);
            }
        }
        Value::Pointer(Pointer::Entity(entity)) => {
            walk.embedded.push(entity.id);
            if depth < 8 {
                walk_entity(entity, needles, walk, depth + 1);
            }
        }
        _ => {}
    }
}

fn walk_entity(entity: &Entity<&[u8]>, needles: &HashSet<i64>, walk: &mut Walk, depth: usize) {
    for (_, body) in &entity.components {
        match parses(body) {
            Some(doc) => {
                for field in doc.sections.iter().flat_map(|s| &s.fields) {
                    walk_value(&field.value, needles, walk, depth);
                }
            }
            None => walk.unparsed += 1,
        }
    }
}

#[test]
fn private_profile_renders_for_a_made_up_player() {
    let (Some(template_path), Some(shared_path)) = (
        std::env::var_os("TROVEPS_PRIVATE_TEMPLATE"),
        std::env::var_os("TROVEPS_PRIVATE_SHARED"),
    ) else {
        eprintln!(
            "note: private_profile_renders_for_a_made_up_player: TROVEPS_PRIVATE_TEMPLATE and \
             TROVEPS_PRIVATE_SHARED name no files; skipping"
        );
        return;
    };
    let template_path = PathBuf::from(template_path);
    // Errors name the path, line numbers, component types and counts only.
    let template = ProfileTemplate::load(&template_path).unwrap_or_else(|e| panic!("{e}"));
    let shared =
        CapturedEntryContent::load(&PathBuf::from(shared_path)).unwrap_or_else(|e| panic!("{e}"));
    println!("template: {}", template.summary());
    println!("shared entry: {}", shared.summary());
    assert!(shared.is_shared(), "the entry file is not a shared /2 file");
    let template = Arc::new(template);
    let content = AssembledEntryContent::new(Arc::new(shared), Arc::clone(&template))
        .unwrap_or_else(|e| panic!("{e}"));
    let (captured_own, template_ability_ids) = template_ids(&template_path);
    println!(
        "health in the template: {}; embedded entities: {}",
        if content.player_health().is_some() {
            "present"
        } else {
            "absent"
        },
        content.embedded_entities()
    );

    let starter = content.starter_class().expect("a starter class");
    let entity_id = content.highest_entity_id() + 1;
    let mut rendered_sizes = Vec::new();
    // The made-up player in the starter class, then in another one.
    for (round, class) in [starter, (starter + 1) % 18].into_iter().enumerate() {
        let fresh: Vec<u64> = (0..content.embedded_entities() as u64)
            .map(|i| entity_id + 1 + i + 1000 * round as u64)
            .collect();
        let name = format!("Zq Madeup{round}");
        let position = [12.5, 90.0, -7.5];
        let entry = EntryContext::new(
            1,
            "hub",
            WorldKind::Hub,
            1,
            900_000_000_000_001,
            entity_id,
            [12, 90, -8],
        )
        .with_profile(
            PlayerProfile::new(name.clone(), class, position),
            fresh.clone(),
        );
        let loaded = content.player_loaded(&entry);
        let own = loaded
            .iter()
            .find(|m| m.type_id == wire::WorldLocalPlayerLoaded::TYPE_ID)
            .expect("a WORLD_LOCAL_PLAYER_LOADED");
        assert!(
            troved::protocol::parse_local_player_loaded(own) == Some(entity_id),
            "the own WORLD_LOCAL_PLAYER_LOADED names another entity"
        );
        let blob = own
            .field(2)
            .and_then(|f| f.value.as_bytes())
            .expect("field 2 holds the own entity");
        let entity = binfab::parse_entity(blob).expect("the own entity frames");
        assert!(
            binfab::assemble_entity(&entity) == blob.as_ref(),
            "the own entity reassembles to other bytes"
        );
        assert!(
            u64::try_from(entity.id).ok() == Some(entity_id),
            "the header holds another id"
        );
        let parsed = entity
            .components
            .iter()
            .filter(|(_, body)| parses(body).is_some())
            .count();

        // The player's values where render_own puts them.
        let name_doc = parses(entity.component(0x00).expect("component 0")).expect("parses");
        assert!(
            name_doc.sections[1].get(2).and_then(Value::as_str) == Some(name.as_str()),
            "the name slot does not hold the made-up name"
        );
        let class_doc = parses(entity.component(0x14).expect("component 0x14")).expect("parses");
        assert!(
            class_doc
                .root()
                .and_then(|r| r.get(2))
                .and_then(Value::as_zigzag)
                == Some(class),
            "the class component does not hold the chosen class"
        );
        let transform = parses(entity.component(0x2e).expect("component 0x2e")).expect("parses");
        let at: Vec<f32> = transform
            .root()
            .and_then(|r| r.items(0))
            .expect("a position")
            .iter()
            .filter_map(Value::as_f32)
            .collect();
        assert!(at == position, "the transform does not hold the position");

        // Fresh ids in, the template's out.
        let mut walk = Walk::default();
        walk_entity(&entity, &template_ability_ids, &mut walk, 0);
        let renumbered = walk
            .embedded
            .iter()
            .filter(|id| u64::try_from(**id).is_ok_and(|id| fresh.contains(&id)));
        let renumbered = renumbered.count();
        let template_ids_left = walk
            .embedded
            .iter()
            .filter(|id| template_ability_ids.contains(id))
            .count();
        let own_set = HashSet::from([i64::try_from(captured_own).unwrap_or(i64::MAX)]);
        let mut own_walk = Walk::default();
        walk_entity(&entity, &own_set, &mut own_walk, 0);
        let own_bytes = blob
            .windows(8)
            .filter(|w| *w == captured_own.to_le_bytes())
            .count();
        let player_bytes = blob
            .windows(8)
            .filter(|w| *w == entity_id.to_le_bytes())
            .count();
        println!(
            "round {round} ({}): {} bytes, {} components, {} parse completely ({} embedded bodies \
             do not); embedded entities {} of which {} renumbered, {} with a template id; \
             numbers equal to a template ability id {}; the captured own id as a number {}, as \
             eight bytes {}; the player's id as eight bytes {}",
            if round == 0 {
                "starter class"
            } else {
                "another class"
            },
            blob.len(),
            entity.components.len(),
            parsed,
            walk.unparsed,
            walk.embedded.len(),
            renumbered,
            template_ids_left,
            walk.numbers_matching,
            own_walk.numbers_matching,
            own_bytes,
            player_bytes
        );
        assert!(
            renumbered == fresh.len() && walk.embedded.len() == fresh.len(),
            "not every embedded entity got a fresh id"
        );
        assert!(
            template_ids_left == 0,
            "a template ability id is left in a header"
        );
        assert!(own_bytes == 0, "the captured own id is left as eight bytes");
        rendered_sizes.push(blob.len());
    }
    assert!(rendered_sizes.len() == 2);
}

/// The template's component types, in order, read from the file.
fn template_order(path: &PathBuf) -> Vec<u64> {
    let file = std::fs::File::open(path).expect("the template opens");
    BufReader::new(file)
        .lines()
        .filter_map(|line| {
            let record: Json = serde_json::from_str(&line.expect("a line")).expect("JSON");
            (record.get("type").and_then(Json::as_str) == Some("component"))
                .then(|| record["component"].as_u64().expect("a component type"))
        })
        .collect()
}

/// The field numbers of one section of a body.
fn field_numbers(body: &[u8], section: usize) -> Vec<u64> {
    let doc = parses(body).expect("parses");
    doc.sections
        .get(section)
        .map(|s| s.fields.iter().map(|f| f.number).collect())
        .unwrap_or_default()
}

/// The others' view (docs/showcase.md, P4) on the real files: the template and the stub file
/// `trovecap entity-census` wrote render another player's entity for a made-up player that frames
/// and parses, in the template's order (the strangers' order, docs/research/
/// showcase-profile-template.md section 7), with the player's id, name, class, position, facing
/// and ability ids in it. The files are read in place; the test prints counts, component types
/// and sizes only, and runs when `TROVEPS_PRIVATE_TEMPLATE` and `TROVEPS_PRIVATE_STUBS` name them.
#[test]
fn private_others_view_renders_for_a_made_up_player() {
    let (Some(template_path), Some(stubs_path)) = (
        std::env::var_os("TROVEPS_PRIVATE_TEMPLATE"),
        std::env::var_os("TROVEPS_PRIVATE_STUBS"),
    ) else {
        eprintln!(
            "note: private_others_view_renders_for_a_made_up_player: TROVEPS_PRIVATE_TEMPLATE and \
             TROVEPS_PRIVATE_STUBS name no files; skipping"
        );
        return;
    };
    let template_path = PathBuf::from(template_path);
    let template = ProfileTemplate::load(&template_path).unwrap_or_else(|e| panic!("{e}"));
    let stubs = ComponentStubs::load(&PathBuf::from(stubs_path)).unwrap_or_else(|e| panic!("{e}"));
    println!("template: {}", template.summary());
    println!("stubs: {}", stubs.summary());
    let view = OtherView::new(&template, Some(&stubs)).unwrap_or_else(|e| panic!("{e}"));
    println!("others' view: {}", view.summary());
    let (captured_own, template_ability_ids) = template_ids(&template_path);
    let order = template_order(&template_path);

    let entity_id: u64 = 9_000_001;
    let fresh: Vec<u64> = (0..template.embedded() as u64)
        .map(|i| entity_id + 1 + i)
        .collect();
    let ids = OwnIds {
        entity: entity_id,
        embedded: fresh.clone(),
    };
    let class = (template.starter_class() + 1) % 18;
    let name = "Zq Madeup";
    let position = [12.5, 90.0, -7.5];
    let player = PlayerProfile::new(name, class, position)
        .facing(1.0)
        .with_health(Some(4321.5));
    let blob = view.render(&player, &ids);
    let entity = binfab::parse_entity(&blob).expect("the entity frames");
    assert!(
        binfab::assemble_entity(&entity) == blob,
        "the entity reassembles to other bytes"
    );
    assert!(
        u64::try_from(entity.id).ok() == Some(entity_id),
        "another id"
    );
    let kinds: Vec<u64> = entity.components.iter().map(|(k, _)| *k).collect();
    assert!(
        kinds == order,
        "the components are not in the template's order"
    );
    let parsed = entity
        .components
        .iter()
        .filter(|(_, body)| parses(body).is_some())
        .count();

    // The player's values, in the strangers' fields.
    let name_body = entity.component(0x00).expect("component 0");
    assert!(
        parses(name_body).and_then(|d| d.sections.get(1)?.get(2)?.as_str().map(str::to_owned))
            == Some(name.to_owned()),
        "the name slot does not hold the made-up name"
    );
    let class_body = entity.component(0x14).expect("component 0x14");
    assert!(
        parses(class_body).and_then(|d| d.root()?.get(2)?.as_zigzag()) == Some(class),
        "the class component does not hold the chosen class"
    );
    let transform = parses(entity.component(0x2e).expect("component 0x2e")).expect("parses");
    let floats = |n: u64| -> Vec<f32> {
        transform
            .root()
            .and_then(|r| r.items(n))
            .map(|items| items.iter().filter_map(Value::as_f32).collect())
            .unwrap_or_default()
    };
    assert!(
        floats(0) == position,
        "the transform does not hold the position"
    );
    let q = floats(6);
    assert!(
        q.len() == 4 && (2.0 * q[1].atan2(q[3]) - 1.0).abs() < 1e-5,
        "the transform does not hold the facing"
    );
    let health = parses(entity.component(0x02).expect("component 0x02"))
        .and_then(|d| d.sections.iter().find_map(|s| s.get(22)?.as_f64()));
    assert!(health == Some(4321.5), "the health is not the player's");
    for (component, section, keep) in STRANGER_FIELDS {
        let numbers = field_numbers(entity.component(*component).expect("present"), *section);
        assert!(
            numbers.iter().all(|n| keep.contains(n)),
            "component {component:#x} carries fields strangers do not"
        );
    }

    // Ids: the given ones in, the template's and the captured own id out.
    let mut walk = Walk::default();
    walk_entity(&entity, &template_ability_ids, &mut walk, 0);
    let renumbered = walk
        .embedded
        .iter()
        .filter(|id| u64::try_from(**id).is_ok_and(|id| fresh.contains(&id)))
        .count();
    let template_ids_left = walk
        .embedded
        .iter()
        .filter(|id| template_ability_ids.contains(id))
        .count();
    let own_bytes = blob
        .windows(8)
        .filter(|w| *w == captured_own.to_le_bytes())
        .count();

    // What goes on the wire: the deflated arrival, and a class change's update.
    let full = troved::protocol::player_full_data_of(entity_id, &blob);
    let stream = full
        .field(1)
        .and_then(|f| f.value.as_bytes())
        .expect("a stream");
    let back = troved::protocol::read_zlib_unfinished(stream).expect("it inflates");
    assert!(back == blob, "the stream inflates to other bytes");
    let bar = view.ability_bar(&ids).expect("an ability bar");
    let class_component = view.class_component(class).expect("a class component");
    let update = troved::protocol::entity_update(entity_id, &[bar.clone(), class_component]);
    // Which bodies are byte for byte a form three or more strangers carried, and which not.
    let (stranger_forms, other_forms): (Vec<_>, Vec<_>) = entity
        .components
        .iter()
        .partition(|(kind, body)| stubs.of(*kind).iter().any(|stub| stub.as_slice() == *body));
    let types = |list: &[&(u64, &[u8])]| -> String {
        list.iter()
            .map(|(kind, _)| format!("{kind:#x}"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    println!(
        "others' entity: {} bytes, {} components in the template's order, {} parse completely ({} \
         embedded bodies do not); embedded entities {} of which {} renumbered, {} with a template \
         id; the captured own id as eight bytes {}",
        blob.len(),
        entity.components.len(),
        parsed,
        walk.unparsed,
        walk.embedded.len(),
        renumbered,
        template_ids_left,
        own_bytes
    );
    println!(
        "bodies byte-identical to a stranger's stub: {} of {}; the {} others: {}",
        stranger_forms.len(),
        entity.components.len(),
        other_forms.len(),
        types(&other_forms)
    );
    println!(
        "WORLD_PLAYER_FULL_DATA: {} bytes encoded, its stream {} bytes (level 1, {:.1} to 1); a \
         class change's update {} bytes (ability bar {} bytes)",
        full.encoded_len(),
        stream.len(),
        blob.len() as f64 / stream.len() as f64,
        update.encoded_len(),
        bar.len()
    );
    assert!(
        parsed == entity.components.len(),
        "a component does not parse"
    );
    assert!(
        renumbered == fresh.len() && walk.embedded.len() == fresh.len(),
        "not every embedded entity got the given id"
    );
    assert!(template_ids_left == 0, "a template ability id is left");
    assert!(own_bytes == 0, "the captured own id is left as eight bytes");
}

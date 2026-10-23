//! The entity other players get of a player: its own entity without what only its owner gets
//! ([`others_view`]), and one component of it for an update ([`others_body`]).
//!
//! # What strangers get
//!
//! OBSERVED, the own entity of s1b against the 90 strangers of S1 (docs/research/protocol-map/
//! entities.md section 2, and the strangers' column of components.md, which counts for every field
//! of every component the strangers that hold it, values never shown):
//!
//! - Every field whose flag word has bit 0x2 ([`FieldDef::owner_only`]) is absent from every
//!   stranger and present in the own entity: 0x02 fields 5, 9, 11, 12 and 21, 0x14 all but 2 and 6,
//!   0x00 section 1 fields 21, 22, 26 and 28 among them.
//! - Among the other fields of the own entity's components that travel at all (no bit 0x1), the
//!   only ones no stranger holds are the slots (section 0, field 0, flag word 0) of twelve slot
//!   containers, [`PRIVATE_SLOTS`]. For eleven of them the class's predicate (vtable +0x218) makes
//!   the slots owner-only, and 0x2D8's depends on an argument (FACT, entities.md section 6).
//! - Every other field reaches strangers, the ability bar 0x194 with the ability entities it
//!   embeds and the class inventory 0x1C0 with its gear among them (OBSERVED,
//!   docs/research/showcase-profile-template.md section 7.3).
//!
//! # The projection
//!
//! | What the own entity holds | What the others get |
//! |---|---|
//! | a component's own field with flag bit 0x2 | left out |
//! | the slots of a [`PRIVATE_SLOTS`] container | left out |
//! | any other field | as it came: a pointer with the entity it embeds, an object with every field it holds |
//! | a section | kept with its END, so a component whose fields all go shrinks to its ENDs |
//! | a section or field the schema does not have | as it came |
//! | a component the schema does not have | its sections' ENDs alone: no factory registers it, so the client skips its body (FACT, entities.md section 6, 0x3F2), and nothing only the owner should get can pass in it |
//! | the kind byte, the id, the components and their order | kept |
//!
//! A field inside a nested object stays whatever its flags. The census counts a component's own
//! fields only, so nothing says the official server drops nested ones; and none of a player's
//! components holds one under a field the others get: 10 of the schema's 218 nested classes have
//! an owner-only field (one of them the store's `MTXPurchaseUpdate`, which no component holds),
//! and the 5 of them a player's components use sit under owner-only fields, which go whole (a test
//! in troved's `content/built.rs` pins it).
//!
//! Component 0 is the entity's own fields, and the schema's entry for it describes a player's
//! (entity kind 0, [`wires::ENTITY`]): it is projected in an entity of kind 0 only, and another
//! kind's stays as it came.
//!
//! Status: leaving out the fields with bit 0x2 is OBSERVED for every (component, field) that
//! reaches strangers. That a component whose fields are all owner-only shrinks to its ENDs, the
//! stub strangers carry, is INFERRED (entities.md section 2). That the real client takes such an
//! entity is UNKNOWN until two built players meet (R4 of docs/refactor.md).
//!
//! Every body is read with the full grammar first ([`EntityView::parse`], [`ComponentView::parse`]):
//! bytes the grammar cannot read are an error ([`ReadError`]), never passed on.

use trove_content::binfab::{self, Object};

use crate::schema::{ComponentDef, FieldDef};
use crate::view::{ComponentView, EntityView, ReadError};
use crate::wires;

/// The kind byte of a player entity, whose component 0 the schema's entry describes (FACT,
/// docs/research/protocol-map/entities.md section 1: kind 0 is the player class).
const PLAYER_KIND: u8 = 0;

/// The slot containers whose slots, section 0 field 0 with flag word 0, only the owner gets
/// (module docs): PersonalChest1 to 4 (0xF2 to 0xF8), CurrencyInventory 0x120, OverflowInventory
/// 0x150, BuildInventory 0x192 (the block bag), Deleted 0x2AA, AuctionInventory 0x2CA, GemInventory
/// 0x2D8, PersonalChest5 0x390 and PersonalChest6 0x82E. For all but 0x2D8 the class's predicate
/// at vtable +0x218 makes the slots owner-only, and 0x2D8's depends on an argument (FACT,
/// entities.md section 6). OBSERVED for all twelve: no stranger of the census holds the slots
/// (the strangers' column of components.md).
pub const PRIVATE_SLOTS: [u64; 12] = [
    0xf2, 0xf4, 0xf6, 0xf8, 0x120, 0x150, 0x192, 0x2aa, 0x2ca, 0x2d8, 0x390, 0x82e,
];

/// The entity other players get of the player whose own entity is `entity` (module docs), in the
/// same framing, `[kind][zigzag id][uleb length][components]`, as `WORLD_PLAYER_FULL_DATA` field 1
/// carries it deflated.
///
/// # Errors
///
/// [`ReadError::Framing`] when the framing does not parse, [`ReadError::Body`] for the first body
/// the grammar cannot read.
pub fn others_view(entity: &[u8]) -> Result<Vec<u8>, ReadError> {
    let view = EntityView::parse(entity)?;
    let player = view.kind() == PLAYER_KIND;
    let components = view
        .components()
        .iter()
        .map(|component| {
            let wire = component.wire();
            if wire == wires::ENTITY && !player {
                (wire, component.body().to_vec())
            } else {
                (wire, project(component))
            }
        })
        .collect();
    Ok(binfab::assemble_entity(&binfab::Entity {
        kind: view.kind(),
        id: view.id(),
        components,
    }))
}

/// One whole component body of a player's entity as the other players get it (module docs), for a
/// `WORLD_ENTITY_UPDATE` that rewrites the player's components, such as a class switch. Component
/// 0 is read as a player's own sections.
///
/// # Errors
///
/// [`ReadError::Body`] where the grammar of [`binfab::parse_sections`] stops.
pub fn others_body(wire: u64, body: &[u8]) -> Result<Vec<u8>, ReadError> {
    Ok(project(&ComponentView::parse(wire, body)?))
}

/// `component`'s body without the fields only the owner gets: re-encoded from its sections when
/// one goes, else as it came. A component the schema does not have keeps its sections' ENDs alone
/// (module docs).
fn project(component: &ComponentView<'_>) -> Vec<u8> {
    let Some(def) = component.def() else {
        let ends: Vec<Object<'_>> = component
            .sections()
            .iter()
            .map(|_| Object { fields: Vec::new() })
            .collect();
        return binfab::encode_sections(&ends);
    };
    let mut dropped = false;
    let sections: Vec<Object<'_>> = component
        .sections()
        .iter()
        .enumerate()
        .map(|(section, object)| {
            let mut seen = Vec::with_capacity(object.fields.len());
            let fields = object
                .fields
                .iter()
                .filter(|field| {
                    let rank = seen.iter().filter(|num| **num == field.number).count();
                    seen.push(field.number);
                    let private = owner_only(def, section, field.number, rank);
                    dropped |= private;
                    !private
                })
                .cloned()
                .collect();
            Object { fields }
        })
        .collect();
    if dropped {
        binfab::encode_sections(&sections)
    } else {
        component.body().to_vec()
    }
}

/// Whether the `rank`-th field numbered `num` of section `section` (0 the first) is one only the
/// owner gets: its flag word has bit 0x2, or it is the slots of a [`PRIVATE_SLOTS`] container. A
/// class may list a number more than once, and the client takes a body's fields against its
/// descriptors in order (FACT, docs/research/protocol-map/encoding.md section 3), as
/// [`ComponentView`] reads them; a field the section does not list is not.
fn owner_only(def: &ComponentDef, section: usize, num: u64, rank: usize) -> bool {
    if section == 0 && num == 0 && PRIVATE_SLOTS.contains(&def.wire) {
        return true;
    }
    def.sections
        .get(section)
        .and_then(|fields| fields.iter().filter(|f| f.num == num).nth(rank))
        .is_some_and(FieldDef::owner_only)
}

#[cfg(test)]
mod tests {
    use trove_content::binfab::{Failure, FailureKind};

    use super::*;
    use crate::{Body, EmbeddedEntity, EntityBuilder, Note, Obj, Schema, Val};

    /// The field numbers of each section of a body that reads whole.
    fn numbers(wire: u64, body: &[u8]) -> Vec<Vec<u64>> {
        let view = ComponentView::parse(wire, body).unwrap();
        (0..view.sections().len()).map(|i| view.fields(i)).collect()
    }

    /// A made-up player's own entity, every component built with [`Body`] but three: an empty
    /// class (0x6A, one END), a class the official server writes with two sections (0x7A) and a
    /// component the schema does not have (0x4).
    fn own_entity() -> Vec<u8> {
        let mut own = Body::new(wires::ENTITY).unwrap();
        for (num, value) in [
            (2, Val::Str("Zq Madeup".into())),
            (3, Val::I64(4242)),
            (21, Val::Int(3)),
            (22, Val::I64(1 << 40)),
            (26, Val::Int(2)),
            (28, Val::Int(1)),
            (29, Val::Int(4)),
        ] {
            own.set_in(1, num, value).unwrap();
        }
        let mut health = Body::new(wires::HEALTH).unwrap();
        health
            .set(5, Val::F32(80.0))
            .unwrap()
            .set(9, Val::F64(2.0))
            .unwrap()
            .set(12, Val::Int(15))
            .unwrap()
            .set(21, Val::F32(5.0))
            .unwrap()
            .set(22, Val::F64(617.25))
            .unwrap()
            .set(23, Val::I64(-1))
            .unwrap();
        let mut class = Body::new(wires::CLASS).unwrap();
        class
            .set(0, Val::List(vec![Val::Int(1); 18]))
            .unwrap()
            .set(2, Val::Int(6))
            .unwrap()
            .set(3, Val::Bool(false))
            .unwrap()
            .set(4, Val::List(vec![Val::Int(1); 18]))
            .unwrap()
            .set(6, Val::Int(-1))
            .unwrap();
        // The hotbar holds owner-only fields only.
        let mut hotbar = Body::new(wires::QUICK_SLOT).unwrap();
        hotbar
            .set(1, Val::Int(1))
            .unwrap()
            .set(4, Val::Int(3))
            .unwrap();
        // The block bag: a stack of a block the client builds from its prefab, and the owner's
        // access.
        let stack = Obj::new()
            .with(0, Val::prefab("placeable/block/zq_made_up", 9))
            .with(1, Val::Int(9_999));
        let mut blocks = Body::new(wires::BLOCK_INVENTORY).unwrap();
        blocks
            .set(0, Val::List(vec![Val::Obj(stack)]))
            .unwrap()
            .set(1, Val::Bool(true))
            .unwrap();
        // The ability bar embeds an ability entity, which holds an owner-only field of its own
        // health: a pointer goes whole.
        let mut inner = Body::new(wires::HEALTH).unwrap();
        inner.set(5, Val::F32(1.0)).unwrap();
        let ability = EmbeddedEntity {
            kind: 0x36,
            id: 501,
            components: vec![(wires::HEALTH, inner.encode())],
        };
        let mut bar = Body::new(wires::ABILITY_BAR).unwrap();
        bar.set(
            0,
            Val::List(vec![Val::Obj(
                Obj::new()
                    .with(0, Val::Entity(ability))
                    .with(1, Val::Int(1)),
            )]),
        )
        .unwrap();
        let mut transform = Body::new(wires::TRANSFORM).unwrap();
        transform
            .set(0, Val::Floats(vec![10.5, 90.0, -3.25]))
            .unwrap()
            .set(6, Val::Floats(vec![0.0, 0.6, 0.0, 0.8]))
            .unwrap();
        let mut entity = EntityBuilder::new(PLAYER_KIND, 4242);
        entity
            .push(&own)
            .push(&transform)
            .push(&blocks)
            .push(&bar)
            .push_raw(0x6a, vec![0x1e])
            .push_raw(0x7a, vec![0x1e, 0x1e])
            .push(&hotbar)
            .push(&class)
            .push(&health)
            .push_raw(0x4, vec![0x00, 0x02, 0x1e]);
        entity.assemble()
    }

    #[test]
    fn the_others_lose_what_only_the_owner_gets() {
        let blob = own_entity();
        let own = EntityView::parse(&blob).unwrap();
        let others = others_view(&blob).unwrap();
        let view = EntityView::parse(&others).unwrap();
        // The kind, the id and the components in their order stay.
        assert_eq!((view.kind(), view.id()), (PLAYER_KIND, 4242));
        assert_eq!(
            view.wires().collect::<Vec<_>>(),
            own.wires().collect::<Vec<_>>()
        );
        let body = |wire: u64| view.component(wire).unwrap().body();
        // The own sections keep the name, the social id and f29; f21, f22, f26 and f28 go.
        assert_eq!(
            numbers(wires::ENTITY, body(wires::ENTITY)),
            [vec![], vec![2, 3, 29]]
        );
        let entity = view.component(wires::ENTITY).unwrap();
        assert_eq!(entity.get(1, 2), Some(Val::Str("Zq Madeup".into())));
        assert_eq!(entity.get(1, 3), Some(Val::I64(4242)));
        // Health keeps the current health and f23; the energy and f9, f12 and f21 go.
        assert_eq!(numbers(wires::HEALTH, body(wires::HEALTH)), [vec![22, 23]]);
        assert_eq!(
            view.component(wires::HEALTH).unwrap().field(22),
            Some(Val::F64(617.25))
        );
        // The class keeps the active class and f6.
        assert_eq!(numbers(wires::CLASS, body(wires::CLASS)), [vec![2, 6]]);
        assert_eq!(
            view.component(wires::CLASS).unwrap().field(2),
            Some(Val::Int(6))
        );
        // The hotbar shrinks to its END, the block bag to the owner's access.
        assert_eq!(body(wires::QUICK_SLOT), [0x1e]);
        assert_eq!(body(wires::BLOCK_INVENTORY), [0x10, 0x02, 0x1e]);
        // As they came: the transform, the bar with the ability's own owner-only field, the
        // empty class's END, both of 0x7A's ENDs.
        for wire in [wires::TRANSFORM, wires::ABILITY_BAR, 0x6a, 0x7a] {
            assert_eq!(body(wire), own.component(wire).unwrap().body(), "{wire:#x}");
        }
        assert_eq!(body(0x7a), [0x1e, 0x1e]);
        // The component the schema lacks keeps its END alone: the client skips it.
        assert_eq!(body(0x4), [0x1e]);
        // Everything reads as before: the component the schema lacks and 0x7A's second section
        // are noted as they were, and nothing else is.
        for component in view.components() {
            let wire = component.wire();
            assert_eq!(
                component.notes(),
                own.component(wire).unwrap().notes(),
                "{wire:#x}"
            );
        }
        assert_eq!(
            view.component(0x4).unwrap().notes(),
            [Note::UnknownComponent]
        );
        assert_eq!(
            view.component(0x7a).unwrap().notes(),
            [Note::ExtraSection(1)]
        );
        // A projection changes nothing more the second time, and a body alone projects as in the
        // entity.
        assert_eq!(others_view(&others).unwrap(), others);
        for component in own.components() {
            let wire = component.wire();
            assert_eq!(
                others_body(wire, component.body()).unwrap(),
                body(wire),
                "{wire:#x}"
            );
        }
    }

    #[test]
    fn another_kinds_own_sections_stay_as_they_came() {
        // Component 0 of an ability entity (kind byte 0x36) is not a player's: s1 f21 (token
        // `d0 02`, the value 3), which a player's entry flags owner-only, stays; its health still
        // loses the energy.
        let sections = vec![0x1e, 0xd0, 0x02, 0x06, 0x1e];
        let mut health = Body::new(wires::HEALTH).unwrap();
        health
            .set(5, Val::F32(1.0))
            .unwrap()
            .set(22, Val::F64(5.0))
            .unwrap();
        let mut entity = EntityBuilder::new(0x36, 77);
        entity
            .push_raw(wires::ENTITY, sections.clone())
            .push(&health);
        let others = others_view(&entity.assemble()).unwrap();
        let view = EntityView::parse(&others).unwrap();
        assert_eq!((view.kind(), view.id()), (0x36, 77));
        assert_eq!(view.component(wires::ENTITY).unwrap().body(), sections);
        assert_eq!(
            numbers(wires::HEALTH, view.component(wires::HEALTH).unwrap().body()),
            [vec![22]]
        );
        // In a player entity the same sections lose f21.
        let mut player = EntityBuilder::new(PLAYER_KIND, 77);
        player.push_raw(wires::ENTITY, sections);
        let others = others_view(&player.assemble()).unwrap();
        let view = EntityView::parse(&others).unwrap();
        assert_eq!(view.component(wires::ENTITY).unwrap().body(), [0x1e, 0x1e]);
    }

    #[test]
    fn what_the_grammar_cannot_read_is_refused() {
        // A transform cut inside its position, between two bodies that read.
        let mut health = Body::new(wires::HEALTH).unwrap();
        health.set(5, Val::F32(1.0)).unwrap();
        let mut entity = EntityBuilder::new(PLAYER_KIND, 77);
        entity
            .push(&health)
            .push_raw(wires::TRANSFORM, vec![0x0c, 0x34, 0x00, 0x00])
            .push_default(wires::LOCOMOTION)
            .unwrap();
        assert!(matches!(
            others_view(&entity.assemble()),
            Err(ReadError::Body {
                wire: wires::TRANSFORM,
                failure: Failure {
                    kind: FailureKind::Truncated,
                    ..
                }
            })
        ));
        // A delta is not a whole body: the hide mask's sparse vector.
        let hide = [0xbe, 0x02, 0xd0, 0x06, 0x04, 0x12, 0x08, 0x1e];
        assert!(matches!(
            others_body(wires::EQUIPMENT, &hide),
            Err(ReadError::Body {
                wire: wires::EQUIPMENT,
                ..
            })
        ));
        assert!(matches!(
            others_view(&[0x00, 0x02, 0x05]),
            Err(ReadError::Framing(_))
        ));
        assert!(others_body(wires::HEALTH, &[0x00]).is_err());
    }

    #[test]
    fn every_mockup_keeps_exactly_what_strangers_get() {
        // The protocol map's mockups: a made-up body for every component class the exe
        // registers, owner-only fields in (view.rs reads them all as their classes).
        let fixtures = include_str!("../../trove-content/tests/fixtures/protomap/components.txt");
        let schema = Schema::get();
        let (mut mocked, mut changed, mut shrunk) = (Vec::new(), Vec::new(), 0);
        for line in fixtures
            .lines()
            .filter(|l| !l.starts_with('#') && !l.is_empty())
        {
            let (id, hex) = line.split_once(' ').expect("<wire> <hex>");
            let wire = u64::from_str_radix(id.trim_start_matches("0x"), 16).expect("wire");
            mocked.push(wire);
            let body: Vec<u8> = (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("hex"))
                .collect();
            let def = schema.component(wire).expect(id);
            let others = others_body(wire, &body).unwrap_or_else(|e| panic!("{id}: {e}"));
            // Every section stays with its END; a field stays exactly when strangers get it.
            let before = numbers(wire, &body);
            let after = numbers(wire, &others);
            assert_eq!(before.len(), after.len(), "{id}");
            for (section, (before, after)) in before.iter().zip(&after).enumerate() {
                let kept: Vec<u64> = before
                    .iter()
                    .copied()
                    .filter(|num| {
                        let slots = section == 0 && *num == 0 && PRIVATE_SLOTS.contains(&wire);
                        let private = def.field(section, *num).is_some_and(FieldDef::owner_only);
                        !slots && !private
                    })
                    .collect();
                assert_eq!(&kept, after, "{id} s{section}");
            }
            if others == body {
                continue;
            }
            changed.push(wire);
            if others.iter().all(|b| *b == 0x1e) {
                shrunk += 1;
            }
            // A changed body still reads as its class, and the projection is done once.
            let view = ComponentView::parse(wire, &others).unwrap();
            assert!(
                view.notes()
                    .iter()
                    .all(|n| matches!(n, Note::Mistyped { .. })),
                "{id}"
            );
            assert_eq!(others_body(wire, &others).unwrap(), others, "{id}");
        }
        // The mocked classes with an owner-only field to lose, or private slots, change, some of
        // them to their ENDs alone. (The file has 0x83E twice and no 0x364.)
        let expected: Vec<u64> = schema
            .components()
            .filter(|c| mocked.contains(&c.wire))
            .filter(|c| {
                PRIVATE_SLOTS.contains(&c.wire)
                    || c.sections
                        .iter()
                        .flatten()
                        .any(|f| f.owner_only() && !f.never_sent())
            })
            .map(|c| c.wire)
            .collect();
        changed.sort_unstable();
        changed.dedup();
        assert_eq!(changed, expected);
        assert!(shrunk > 0 && shrunk < changed.len(), "{shrunk}");
    }
}

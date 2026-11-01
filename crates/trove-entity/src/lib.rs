//! The client's component classes as a schema, and entity bodies built and checked against it.
//!
//! troved builds each player from the game's data and its own records (PLAN.md, milestone A)
//! instead of patching a captured entity. This crate is the layer under that builder:
//!
//! - [`Schema`] is `protocol/components/p1-103-457.yaml`: every component class the 103-457 client
//!   registers, with its sections, field numbers, serializer types, flag words, constructor defaults
//!   and nested classes, read from the client's code (docs/research/protocol-map/components.md).
//! - [`Body`] is one component's body under construction. It takes only fields the class has, in
//!   the type the class reads, never one the client does not read; every field it is not given keeps
//!   the client's default.
//! - [`Delta`] is one component's change: what an update or a form-A spawn changes of a component
//!   the client holds, fields whole and vectors and maps in part, under the same checks.
//! - [`ObjectBuilder`] is one object of a nested class, built under the same checks: an object no
//!   component holds, such as the store's book and its answer to a purchase.
//! - [`EntityBuilder`] frames bodies into an entity as `WORLD_LOCAL_PLAYER_LOADED` and the spawn
//!   messages carry it; [`UpdateBuilder`] frames bodies and deltas into the component run
//!   `WORLD_ENTITY_UPDATE` field 1 carries.
//! - [`ComponentView`], [`EntityView`] and [`UpdateView`] read bodies, entities and update runs
//!   back against the schema, whole or as deltas, and report what the schema does not expect;
//!   [`ObjectView`] reads an object of a nested class the same way, and [`plot_lot`] a plot's lot.
//! - [`others_view`] is the entity other players get of a player: its own entity without the
//!   fields only the owner gets, by the schema's flag words (OBSERVED on strangers' entities);
//!   [`others_body`] is one component of it.
//! - [`wires`] names the component wire ids troved and the tools use.
//! - [`rules`] checks an encoded own player against the client's rules (alive, level, body), the
//!   stats as the client computes them.
//!
//! Nothing here comes from a capture.

mod body;
mod delta;
mod object;
mod project;
pub mod rules;
mod schema;
mod view;
pub mod wires;

pub use body::{Body, BuildError, EmbeddedEntity, Obj, Val, prefab_payload};
pub use delta::{Delta, UpdateBuilder};
pub use object::ObjectBuilder;
pub use project::{PRIVATE_SLOTS, others_body, others_view};
pub use schema::{
    ClassDef, ComponentDef, ElementDef, FLAG_NEVER_SENT, FLAG_OWNER_ONLY, FORMAT, FieldDef,
    FieldType, POLYMORPHIC, Schema, SchemaError,
};
pub use view::{
    Change, ComponentView, EntityView, NamedPatch, Note, ObjectView, Patch, ReadError, UpdateView,
    embedded, plot_lot,
};

use trove_content::binfab;

/// An entity under construction: its kind byte, id and component bodies in order.
#[derive(Debug, Clone)]
pub struct EntityBuilder {
    kind: u8,
    id: i64,
    components: Vec<(u64, Vec<u8>)>,
}

impl EntityBuilder {
    /// An entity of this kind byte and id with no components.
    pub fn new(kind: u8, id: i64) -> Self {
        Self {
            kind,
            id,
            components: Vec::new(),
        }
    }

    /// Appends a component built here.
    pub fn push(&mut self, body: &Body) -> &mut Self {
        self.components.push((body.wire(), body.encode()));
        self
    }

    /// Appends component `wire` with every field at the client's default.
    pub fn push_default(&mut self, wire: u64) -> Result<&mut Self, BuildError> {
        let body = Body::new(wire)?;
        Ok(self.push(&body))
    }

    /// Appends a component whose body was encoded elsewhere (the entity's own section 0x00, which
    /// is not a registered component).
    pub fn push_raw(&mut self, wire: u64, body: Vec<u8>) -> &mut Self {
        self.components.push((wire, body));
        self
    }

    /// The component wire ids, in order.
    pub fn wires(&self) -> impl Iterator<Item = u64> + '_ {
        self.components.iter().map(|(wire, _)| *wire)
    }

    /// The framed entity: `[kind][zigzag id][uleb length][components]`.
    pub fn assemble(&self) -> Vec<u8> {
        binfab::assemble_entity(&binfab::Entity {
            kind: self.kind,
            id: self.id,
            components: self.components.clone(),
        })
    }

    /// This entity as a pointer's embedded entity.
    pub fn embedded(self) -> EmbeddedEntity {
        EmbeddedEntity {
            kind: self.kind,
            id: self.id,
            components: self.components,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entity_frames_its_bodies() {
        let mut health = Body::new(0x02).unwrap();
        health.set(22, Val::F64(10.5)).unwrap();
        let mut entity = EntityBuilder::new(0, 77);
        entity.push(&health).push_default(0x58).unwrap();
        let bytes = entity.assemble();
        let parsed = binfab::parse_entity(&bytes).unwrap();
        assert_eq!((parsed.kind, parsed.id), (0, 77));
        assert_eq!(
            parsed
                .components
                .iter()
                .map(|(w, _)| *w)
                .collect::<Vec<_>>(),
            [0x02, 0x58]
        );
        assert_eq!(parsed.component(0x58), Some(&[0x1e, 0x1e][..]));
    }
}

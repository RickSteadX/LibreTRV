//! The client's component classes as a schema, plus builders and readers for entity bodies that
//! are checked against it. trvd's player builder sits on top of this crate.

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
pub use project::{PRIVATE_SLOTS, others_body, others_parts, others_view};
pub use schema::{
    ClassDef, ComponentDef, ElementDef, FORMAT, FieldDef, FieldType, POLYMORPHIC, Schema,
    SchemaError,
};
pub use view::{
    Change, ComponentView, EntityView, NamedPatch, Note, ObjectView, Patch, ReadError, UpdateView,
    plot_lot,
};

use libretrv_content::binfab;

/// An entity under construction: its kind byte, id and component bodies in order.
#[derive(Debug, Clone)]
pub struct EntityBuilder {
    kind: u8,
    id: i64,
    components: Vec<(u64, Vec<u8>)>,
}

impl EntityBuilder {
    /// Creates an entity with this kind byte and id and no components.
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

    /// Appends a component whose body was encoded elsewhere, such as section 0x00 with the
    /// entity's own fields, which is not a registered component.
    pub fn push_raw(&mut self, wire: u64, body: Vec<u8>) -> &mut Self {
        self.components.push((wire, body));
        self
    }

    /// Returns the component wire ids, in order.
    pub fn wires(&self) -> impl Iterator<Item = u64> + '_ {
        self.components.iter().map(|(wire, _)| *wire)
    }

    /// Frames the entity as `[kind][zigzag id][uleb length][components]`.
    pub fn assemble(&self) -> Vec<u8> {
        binfab::assemble_entity(&binfab::Entity {
            kind: self.kind,
            id: self.id,
            components: self
                .components
                .iter()
                .map(|(wire, body)| (*wire, body.as_slice()))
                .collect(),
        })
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

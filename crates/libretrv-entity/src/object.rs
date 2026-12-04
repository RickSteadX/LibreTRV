//! Objects of the schema's nested classes, built and checked as [`crate::Body`] builds a
//! component's body: binfab objects no component holds, such as the store's book
//! (`MTXMetadataBook`) and its purchase answer (`MTXPurchaseUpdate`), which travel as a net event's
//! text parameter (docs/research/showcase-store.md section 8). The book is read with the binfab
//! reader (FACT, `FUN_140921250`), so a field left out keeps the constructor's default.

use crate::body::{
    BuildError, Obj, READ_UNSENT, Val, check, check_value, encode_obj, only_section,
};
use crate::schema::{ClassDef, Schema};

/// An object of a nested class of the schema under construction.
#[derive(Debug, Clone)]
pub struct ObjectBuilder {
    class: String,
    obj: Obj,
}

impl ObjectBuilder {
    /// An empty object of the schema's class `class`: every field at the client's default.
    ///
    /// # Errors
    ///
    /// [`BuildError::UnknownClass`] when the schema has no class of that name.
    pub fn new(class: &str) -> Result<Self, BuildError> {
        let def = Schema::get()
            .class(class)
            .ok_or_else(|| BuildError::UnknownClass(class.to_owned()))?;
        Ok(Self {
            class: class.to_owned(),
            obj: Obj {
                sections: vec![Vec::new(); def.sections.len()],
            },
        })
    }

    pub fn class(&self) -> &str {
        &self.class
    }

    /// Sets field `num` in the one section of the class that has it.
    ///
    /// # Errors
    ///
    /// As [`crate::Body::set`].
    pub fn set(&mut self, num: u64, value: Val) -> Result<&mut Self, BuildError> {
        let section = only_section(&self.def().sections, num, &self.class)?;
        self.set_in(section, num, value)
    }

    /// Sets field `num` of section `section`.
    ///
    /// # Errors
    ///
    /// As [`crate::Body::set_in`].
    pub fn set_in(
        &mut self,
        section: usize,
        num: u64,
        value: Val,
    ) -> Result<&mut Self, BuildError> {
        let field = self
            .def()
            .field(section, num)
            .ok_or_else(|| BuildError::NoSuchField {
                at: self.class.clone(),
                section,
                num,
            })?;
        check(field, &value, &self.class)?;
        self.obj.put(section, num, value);
        Ok(self)
    }

    /// Sets field `num` in the one section of the class that has it, a never-sent field (flag
    /// 0x1) the official server sends in an object the client reads whole: an `MTXProduct`'s
    /// f26 alone, its kind. The client's binfab reader of a text parameter starts its masks at
    /// 0, so it takes such a field (FACT, `FUN_140921250` runs `FUN_14091b820`;
    /// docs/research/protocol-map/encoding.md section 3).
    ///
    /// # Errors
    ///
    /// [`BuildError::NotObserved`] for any other field; as [`ObjectBuilder::set`] for a value the
    /// field's type cannot take.
    pub fn set_read(&mut self, num: u64, value: Val) -> Result<&mut Self, BuildError> {
        if !READ_UNSENT.contains(&(self.class.as_str(), num)) {
            return Err(BuildError::NotObserved {
                at: self.class.clone(),
                section: 0,
                num,
                why: "is no never-sent field an object's reader takes",
            });
        }
        let section = only_section(&self.def().sections, num, &self.class)?;
        let field = self
            .def()
            .field(section, num)
            .ok_or_else(|| BuildError::NoSuchField {
                at: self.class.clone(),
                section,
                num,
            })?;
        check_value(field, &value, &self.class)?;
        self.obj.put(section, num, value);
        Ok(self)
    }

    /// The value set for field `num` of section `section`.
    pub fn get(&self, section: usize, num: u64) -> Option<&Val> {
        self.obj.get(section, num)
    }

    /// The object's bytes: each section's set fields in ascending number, each section closed by
    /// END, as a text parameter carries it.
    pub fn encode(&self) -> Vec<u8> {
        encode_obj(&self.obj, &self.def().sections)
    }

    /// The object as a field value or a container element of another object or body, where it is
    /// checked again against the class that field names.
    pub fn into_val(self) -> Val {
        Val::Obj(self.obj)
    }

    fn def(&self) -> &'static ClassDef {
        Schema::get()
            .class(&self.class)
            .expect("an object's class is in the schema")
    }
}

#[cfg(test)]
mod tests {
    use libretrv_content::binfab::{self, Element, Value};

    use super::*;
    use crate::schema::{FieldType, POLYMORPHIC};

    fn parse(bytes: &[u8]) -> binfab::Document<'_> {
        let doc = binfab::parse_sections(bytes);
        assert!(doc.is_complete(), "{:?}", doc.failure);
        assert_eq!(binfab::encode_document(&doc), bytes, "writes back whole");
        doc
    }

    fn text(value: &str) -> Val {
        Val::Str(value.to_owned())
    }

    /// A price of the store's book: currency, amount, and the flag S1 sends as 0.
    fn price(currency: &str) -> Val {
        let mut price = ObjectBuilder::new("MTXPrice").unwrap();
        price
            .set(0, text(currency))
            .unwrap()
            .set(1, Val::Int(0))
            .unwrap()
            .set(2, Val::Bool(false))
            .unwrap();
        price.into_val()
    }

    /// A made-up product in the fields trvd's class page sets.
    fn product() -> ObjectBuilder {
        let mut product = ObjectBuilder::new("MTXProduct").unwrap();
        product
            .set(0, text("ZQ_PRODUCT"))
            .unwrap()
            .set(1, text("$Zq_name"))
            .unwrap()
            .set(2, text("$Zq_description"))
            .unwrap()
            .set(3, Val::List(vec![text("ui/zq.dds")]))
            .unwrap()
            .set(9, Val::List(vec![price("ZQC")]))
            .unwrap()
            .set(20, text("ZQPAGE"))
            .unwrap()
            .set(28, Val::Int(0))
            .unwrap()
            .set(44, Val::Int(-1))
            .unwrap();
        product
    }

    #[test]
    fn a_product_checks_against_mtx_product() {
        let product = product();
        assert_eq!(product.class(), "MTXProduct");
        let bytes = product.encode();
        let doc = parse(&bytes);
        let root = doc.root().unwrap();
        // Fields go out in ascending number, each in the wire its type travels in.
        let numbers: Vec<u64> = root.fields.iter().map(|f| f.number).collect();
        assert_eq!(numbers, [0, 1, 2, 3, 9, 20, 28, 44]);
        assert_eq!(root.str(0), Some("ZQ_PRODUCT"));
        let images = root.items(3).unwrap();
        assert_eq!(images, [Value::Bytes(b"ui/zq.dds")]);
        let prices = root.items(9).unwrap();
        let price = prices[0].as_object().unwrap();
        assert_eq!(price.str(0), Some("ZQC"));
        assert_eq!(price.get(1), Some(&Value::Varint(0)));
        assert_eq!(price.get(2), Some(&Value::Varint(0)));
        assert_eq!(root.get(44).and_then(Value::as_zigzag), Some(-1));

        // What MTXProduct does not have, or takes in another type, is refused.
        let mut product = ObjectBuilder::new("MTXProduct").unwrap();
        assert!(matches!(
            product.set(4, text("x")),
            Err(BuildError::NoSuchField { num: 4, .. })
        ));
        assert!(matches!(
            product.set(28, text("Active")),
            Err(BuildError::WrongType {
                expected: FieldType::Enum,
                ..
            })
        ));
        // f19 never travels (flag 0x1).
        assert!(matches!(
            product.set(19, text("")),
            Err(BuildError::NeverSent { num: 19, .. })
        ));
        // A price is checked against MTXPrice, which has no field 7.
        let bad = Val::Obj(Obj::new().with(0, text("ZQC")).with(7, Val::Int(1)));
        assert!(matches!(
            product.set(9, Val::List(vec![bad])),
            Err(BuildError::NoSuchField { num: 7, .. })
        ));
        assert!(matches!(
            product.set(9, Val::List(vec![text("ZQC")])),
            Err(BuildError::BadElements { num: 9, .. })
        ));
        // A refused field is not kept.
        assert_eq!(product.get(0, 9), None);
        assert_eq!(
            ObjectBuilder::new("ZqNoSuchClass").map(|b| b.class().to_owned()),
            Err(BuildError::UnknownClass("ZqNoSuchClass".to_owned()))
        );
    }

    #[test]
    fn a_book_holds_products_and_their_entitlements() {
        let mut grant = ObjectBuilder::new("MTXGrant").unwrap();
        grant
            .set(0, Val::Int(6))
            .unwrap()
            .set(1, text("ZqClass"))
            .unwrap()
            .set(2, Val::F32(1.0))
            .unwrap()
            .set(3, text(""))
            .unwrap();
        let mut entitlement = ObjectBuilder::new("MTXEntitlement").unwrap();
        entitlement
            .set(0, text("ZQ_PRODUCT"))
            .unwrap()
            .set(1, Val::Bool(false))
            .unwrap()
            .set(2, Val::List(vec![grant.into_val()]))
            .unwrap();
        let mut book = ObjectBuilder::new("MTXMetadataBook").unwrap();
        book.set(0, text("ZQPAGE"))
            .unwrap()
            .set(1, Val::List(vec![product().into_val()]))
            .unwrap()
            .set(2, Val::List(vec![entitlement.into_val()]))
            .unwrap();
        let bytes = book.encode();
        let doc = parse(&bytes);
        let root = doc.root().unwrap();
        assert_eq!(root.str(0), Some("ZQPAGE"));
        let products = root.items(1).unwrap();
        assert_eq!(products[0].as_object().unwrap().str(0), Some("ZQ_PRODUCT"));
        let entitlements = root.items(2).unwrap();
        let entitlement = entitlements[0].as_object().unwrap();
        assert_eq!(entitlement.get(1), Some(&Value::Varint(0)));
        let grant = entitlement.items(2).unwrap()[0].as_object().unwrap();
        assert_eq!(grant.get(0).and_then(Value::as_zigzag), Some(6));
        assert_eq!(grant.str(1), Some("ZqClass"));
        assert_eq!(grant.get(2).and_then(Value::as_f32), Some(1.0));

        // The book's lists take their classes only: a grant is no product (MTXProduct's f0 is a
        // string, a grant's an enum), and a grant's type is an enum.
        let mut wrong = ObjectBuilder::new("MTXGrant").unwrap();
        wrong.set(0, Val::Int(6)).unwrap();
        assert!(matches!(
            book.set(1, Val::List(vec![wrong.into_val()])),
            Err(BuildError::WrongType {
                num: 0,
                expected: FieldType::String,
                ..
            })
        ));
        let mut grant = ObjectBuilder::new("MTXGrant").unwrap();
        assert!(matches!(
            grant.set(0, text("PlayerClass")),
            Err(BuildError::WrongType {
                expected: FieldType::Enum,
                ..
            })
        ));

        // Left empty, a list of objects is written with an object element, as
        // HandlePaymentMethods writes its own (`2e 00 08`).
        let mut empty = ObjectBuilder::new("MTXMetadataBook").unwrap();
        empty
            .set(0, text("ZQPAGE"))
            .unwrap()
            .set(1, Val::List(Vec::new()))
            .unwrap()
            .set(2, Val::List(Vec::new()))
            .unwrap();
        let bytes = empty.encode();
        let doc = parse(&bytes);
        for num in [1, 2] {
            let Some(Value::Vector { items, element, .. }) = doc.root().unwrap().get(num) else {
                panic!("f{num} is a vector");
            };
            assert!(items.is_empty());
            assert_eq!(*element, Element::Composite(2));
        }
        assert!(bytes.windows(3).any(|w| w == [0x2e, 0x00, 0x08]));
    }

    #[test]
    fn a_purchase_update_holds_its_price_as_an_mtx_price() {
        let schema = Schema::get().class("MTXPurchaseUpdate").unwrap();
        let fields: Vec<(u64, FieldType, u32)> = schema.sections[0]
            .iter()
            .map(|f| (f.num, f.kind, f.flags))
            .collect();
        // FACT, the exe's visitor 0x1405acb90 (protocol/components/p1-103-457.yaml).
        assert_eq!(
            fields,
            [
                (0, FieldType::String, 0x2),
                (1, FieldType::Object, 0x2),
                (2, FieldType::Enum, 0x2),
                (3, FieldType::Enum, 0x2),
                (5, FieldType::String, 0x2),
            ]
        );
        let mut update = ObjectBuilder::new("MTXPurchaseUpdate").unwrap();
        update
            .set(0, text("ZQ_PRODUCT"))
            .unwrap()
            .set(1, price(""))
            .unwrap()
            .set(2, Val::Int(1))
            .unwrap()
            .set(3, Val::Int(3))
            .unwrap()
            .set(5, text(""))
            .unwrap();
        let bytes = update.encode();
        let doc = parse(&bytes);
        let root = doc.root().unwrap();
        let numbers: Vec<u64> = root.fields.iter().map(|f| f.number).collect();
        assert_eq!(numbers, [0, 1, 2, 3, 5]);
        assert_eq!(root.get(1).unwrap().as_object().unwrap().str(0), Some(""));
        assert_eq!(root.get(2).and_then(Value::as_zigzag), Some(1));
        assert_eq!(root.get(3).and_then(Value::as_zigzag), Some(3));
        // f1 is an MTXPrice, no other object, and f4 is not a field.
        let not_a_price = Val::Obj(Obj::new().with(5, text("x")));
        assert!(matches!(
            update.set(1, not_a_price),
            Err(BuildError::NoSuchField { num: 5, .. })
        ));
        assert!(matches!(
            update.set(4, Val::Int(0)),
            Err(BuildError::NoSuchField { num: 4, .. })
        ));
    }

    /// The vector or map field `num` of `object`, with its element tag and length.
    fn container(object: &binfab::Object<'_>, num: u64) -> (Element, usize) {
        match object.get(num) {
            Some(Value::Vector { items, element, .. }) => (*element, items.len()),
            Some(Value::Map {
                entries, element, ..
            }) => (*element, entries.len()),
            other => panic!("f{num} is no container: {other:?}"),
        }
    }

    #[test]
    fn empty_containers_at_any_depth_take_the_tags_the_client_reads() {
        // A zone with empty arrays, in a scenario with empty ones of its own, in a world
        // definition: every empty container is written with the element tag the client's reader
        // takes for its field, as its class gives it, however deep it sits.
        let mut zone = ObjectBuilder::new("ScenarioObjective").unwrap();
        zone.set(0, text("$Zq_zone"))
            .unwrap()
            .set(9, Val::List(Vec::new()))
            .unwrap()
            .set(17, Val::List(Vec::new()))
            .unwrap()
            .set(27, Val::List(Vec::new()))
            .unwrap();
        let mut scenario = ObjectBuilder::new("Scenario").unwrap();
        scenario
            .set(2, Val::List(vec![zone.into_val()]))
            .unwrap()
            .set(28, Val::Map(Vec::new()))
            .unwrap()
            .set(31, Val::List(Vec::new()))
            .unwrap();
        let mut world = ObjectBuilder::new("class_14094d980").unwrap();
        world.set(8, scenario.into_val()).unwrap();
        let bytes = world.encode();
        let doc = parse(&bytes);
        let scenario = doc.root().unwrap().get(8).unwrap().as_object().unwrap();
        // Strings, objects (InvaderData), enums and a map of objects.
        let zone = scenario.items(2).unwrap()[0].as_object().unwrap();
        assert_eq!(container(zone, 9), (Element::Scalar(0x8), 0));
        assert_eq!(container(zone, 17), (Element::Scalar(0x8), 0));
        assert_eq!(container(zone, 27), (Element::Composite(2), 0));
        assert_eq!(container(scenario, 31), (Element::Scalar(0x0), 0));
        assert_eq!(container(scenario, 28), (Element::Composite(2), 0));
        // Where the client reads only objects, a builder may put nothing else.
        let mut scenario = ObjectBuilder::new("Scenario").unwrap();
        assert!(matches!(
            scenario.set(2, Val::List(vec![text("$Zq_zone")])),
            Err(BuildError::BadElements { num: 2, .. })
        ));
        assert!(matches!(
            scenario.set(31, Val::List(vec![text("Zq")])),
            Err(BuildError::BadElements { num: 31, .. })
        ));
    }

    /// A made-up atlas requirement: the zone level 3, not by world.
    fn level_requirement() -> Val {
        let mut level = ObjectBuilder::new("ZoneRankPowerRank").unwrap();
        level
            .set_in(1, 0, Val::Int(3))
            .unwrap()
            .set_in(1, 1, Val::Bool(false))
            .unwrap();
        let mut holder = ObjectBuilder::new(POLYMORPHIC).unwrap();
        holder
            .set(0, text("ZoneRankPowerRank"))
            .unwrap()
            .set(1, level.into_val())
            .unwrap();
        holder.into_val()
    }

    #[test]
    fn a_polymorphic_object_holds_the_class_its_f0_names() {
        let mut portal = ObjectBuilder::new("portaldata").unwrap();
        portal
            .set(29, Val::List(vec![level_requirement()]))
            .unwrap();
        let bytes = portal.encode();
        // f1 holds both sections of ZoneRankPowerRank, the base's empty: `ae 01`, END, `00 06 10
        // 00` (f0 3, f1 false), END, then the holder's END.
        let held = [0xae, 0x01, 0x1e, 0x00, 0x06, 0x10, 0x00, 0x1e, 0x1e];
        assert!(bytes.windows(held.len()).any(|w| w == held), "{bytes:02x?}");
        parse(&bytes);

        // The held object is checked against the class f0 names: ZoneRankPowerRank's own section
        // has no field 2, and its f0 is an int.
        let mut holder = ObjectBuilder::new(POLYMORPHIC).unwrap();
        let wrong = Obj {
            sections: vec![Vec::new(), vec![(2, Val::Int(1))]],
        };
        holder
            .set(0, text("ZoneRankPowerRank"))
            .unwrap()
            .set(1, Val::Obj(wrong))
            .unwrap();
        assert!(matches!(
            portal.set(29, Val::List(vec![holder.into_val()])),
            Err(BuildError::NoSuchField {
                section: 1,
                num: 2,
                ..
            })
        ));
        let mut holder = ObjectBuilder::new(POLYMORPHIC).unwrap();
        let wrong = Obj {
            sections: vec![Vec::new(), vec![(0, text("3"))]],
        };
        holder
            .set(0, text("ZoneRankPowerRank"))
            .unwrap()
            .set(1, Val::Obj(wrong))
            .unwrap();
        assert!(matches!(
            portal.set(29, Val::List(vec![holder.into_val()])),
            Err(BuildError::WrongType {
                num: 0,
                expected: FieldType::Int,
                ..
            })
        ));
        // A name the schema does not have leaves f1 unchecked, as an object of no known class.
        let mut holder = ObjectBuilder::new(POLYMORPHIC).unwrap();
        holder
            .set(0, text("ZqRequirement"))
            .unwrap()
            .set(1, Val::Obj(Obj::new().with(9, Val::Int(1))))
            .unwrap();
        portal.set(29, Val::List(vec![holder.into_val()])).unwrap();
    }
}

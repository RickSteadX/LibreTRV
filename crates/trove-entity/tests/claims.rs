//! The claim classes of the component schema (rewards step RW0): the claims of component 0x2E8
//! in the forms the official server wrote them, built from made-up values, and every claim
//! template of the install read by the class it names.

use std::collections::BTreeMap;

use trove_content::Install;
use trove_content::binfab::{self, Value};
use trove_content::tables::{CLAIM_DIR, template_claim};
use trove_entity::{
    Body, Change, ComponentView, Delta, Obj, ObjectBuilder, ObjectView, POLYMORPHIC, Schema, Val,
};

/// The claims component, owner only.
const CLAIMS: u64 = 0x2E8;

fn text(s: &str) -> Val {
    Val::Str(s.to_owned())
}

/// A time, Unix ms in a `timepoint`.
fn time() -> Val {
    Val::Obj(Obj::new().with(0, Val::I64(1_790_000_000_000)))
}

/// A claim of `class` as a map element: the base section's id, state 2, a description, the time,
/// a template key and f11, then `own`, each later section's fields. The delta checks it.
fn claim(class: &str, own: &[&[(u64, Val)]]) -> Val {
    let mut claim = Obj::new()
        .with(1, text("0a1b2c3d-4e5f-1a2b-8c3d-4e5f6a7b8c9d"))
        .with(2, Val::Int(2))
        .with(4, Val::List(vec![text("$Claims_PurchaseDescription")]))
        .with(9, time())
        .with(10, text("tome_flux"))
        .with(11, Val::Bool(true));
    for (section, fields) in own.iter().enumerate() {
        for (num, value) in *fields {
            claim.put(section + 1, *num, value.clone());
        }
    }
    Val::Obj(Obj::new().with(0, text(class)).with(1, Val::Obj(claim)))
}

#[test]
fn claims_read_as_the_client_reads_them() {
    // The three forms of the goldens' adds (rewards design section 2.1), each read back as built,
    // with no field the schema does not expect.
    let item = Obj::new()
        .with(0, text("item/crafting/flux"))
        .with(1, Val::Int(100));
    let pet = Obj::new()
        .with(0, Val::Int(3))
        .with(1, text("collections/pet/example"));
    let forms = [
        claim("claimprefab", &[&[(0, Val::List(vec![Val::Obj(item)]))]]),
        claim(
            "claimcollectable",
            &[&[(0, Val::List(vec![Val::Obj(pet)]))]],
        ),
        claim(
            "claimpoints",
            &[&[(1, time())], &[(0, Val::Int(100)), (1, text("Badge"))]],
        ),
    ];
    for (key, form) in forms.iter().enumerate() {
        let mut delta = Delta::new(CLAIMS).unwrap();
        delta.insert_entry(0, key as u64, form.clone()).unwrap();
        let bytes = delta.encode();
        let view = ComponentView::parse_delta(CLAIMS, &bytes).unwrap();
        assert!(view.notes().is_empty(), "{key}: {:?}", view.notes());
        let patch = view.patch(0, 0).unwrap();
        assert_eq!(
            patch.entries,
            vec![(key as u64, Change::Replace(form.clone()))]
        );
    }

    // The seen answer, id-free (goldens map section 2.2): key 3 of a map of 4 gets f13 in the
    // first section of its claim, then an END for the claim's second section and one for the
    // element: field 0 map `4e`, header 4 `ae 04`, key 3 op 2 `34`, f1 `ae 01`, f13 true
    // `d0 01 02`, END, END, END, the map's end `08` and the body's END.
    let mut seen = ObjectBuilder::new("claimprefab").unwrap();
    seen.set_in(0, 13, Val::Bool(true)).unwrap();
    let mut holder = ObjectBuilder::new(POLYMORPHIC).unwrap();
    holder.set(1, seen.into_val()).unwrap();
    let mut delta = Delta::new(CLAIMS).unwrap();
    delta
        .patch_entry(0, 3, holder.into_val())
        .unwrap()
        .map_count(0, 4)
        .unwrap();
    let expected = [
        0x4e, 0xae, 0x04, 0x34, 0xae, 0x01, 0xd0, 0x01, 0x02, 0x1e, 0x1e, 0x1e, 0x08, 0x1e,
    ];
    assert_eq!(delta.encode(), expected);

    // Every template of the install (gated on TROVE_INSTALL): its claim names one of the schema's
    // classes, holds nothing the class does not and fits the 0x2E8 body.
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        return;
    };
    let install = Install::open(root).unwrap();
    let mut classes = BTreeMap::<String, usize>::new();
    let mut failed = Vec::new();
    for entry in install.entries_in_dir(CLAIM_DIR) {
        let data = install.read_entry(entry).unwrap();
        let doc = binfab::parse_sections(&data);
        let Some(Value::StringMap { entries, .. }) = doc.root().and_then(|root| root.get(0)) else {
            panic!("{}: no claims", entry.path());
        };
        for (key, template) in entries {
            let key = String::from_utf8_lossy(key);
            let sections = template.as_sections().unwrap();
            // The template's own fields: f0 the expiry seconds, then f1 the claim, and f2 the
            // expiry type in its last section (FACT, `FUN_14058bfe0`).
            let first: Vec<u64> = sections[0].fields.iter().map(|f| f.number).collect();
            let last = sections
                .last()
                .unwrap()
                .fields
                .iter()
                .all(|f| f.number == 2);
            assert!(first.starts_with(&[0, 1]) && last, "{key}: {first:?}");
            // The claim read by its class, every section, base first.
            let (name, claim) = template_claim(sections).unwrap();
            *classes.entry(name.to_ascii_lowercase()).or_default() += 1;
            let Some((class, _)) = Schema::get().polymorphic_class(name) else {
                failed.push(format!("{key}: no class {name}"));
                continue;
            };
            let bytes = binfab::encode_sections(&claim);
            let view = ObjectView::parse(class, &bytes).unwrap();
            if !view.notes().is_empty() {
                failed.push(format!("{key} ({class}): {:?}", view.notes()));
                continue;
            }
            // And its element fits the own 0x2E8 body, as troved lists it.
            let element = Obj::new().with(0, text(class));
            let element = element.with(1, Val::Obj(view.to_obj().unwrap()));
            let mut body = Body::new(CLAIMS).unwrap();
            if let Err(error) = body.set(0, Val::Map(vec![(1, Val::Obj(element))])) {
                failed.push(format!("{key} ({class}): {error}"));
            }
        }
    }
    eprintln!("claim templates by class: {classes:?}");
    assert!(
        failed.is_empty(),
        "{} fail: {:?}",
        failed.len(),
        &failed[..failed.len().min(5)]
    );
    // Each of the six classes has templates (claimtitle has none).
    assert_eq!(classes.len(), 6, "{classes:?}");
}

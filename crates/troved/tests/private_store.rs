//! The store and the class switch on the real files: the product books `trovecap product-books`
//! cut (`troveps-product-books/1`) and the class templates `trovecap class-templates` cut
//! (`troveps-class-templates/1`) load, the class page renders at 0 credits with every class for
//! sale and resolvable to a class of the exe's enum, and every class's bar renders for a made-up
//! player with fresh ability ids and abilities only.
//!
//! The files come from a private capture and stay outside the repository: the test runs only when
//! `TROVEPS_PRIVATE_PRODUCT_BOOKS` or `TROVEPS_PRIVATE_CLASS_TEMPLATES` names them, reads them in
//! place and prints counts only. Its assertions name no value from the files: no product, price,
//! currency, path or class number. Without the variables it prints a note and skips.

use std::collections::HashSet;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;

use serde_json::Value as Json;
use trove_content::binfab::{self, DeltaPointer, Value};
use trove_content::varint;
use troved::world::classes::CLASS_NUMBERS;
use troved::world::content::{ClassTemplates, ProductBooks, empty_book};

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from)
}

/// The class page's category.
const CLASS_PAGE: &[u8] = b"PLAYERCLASS";

#[test]
fn the_real_product_books_sell_every_class_at_zero() {
    let Some(path) = env_path("TROVEPS_PRIVATE_PRODUCT_BOOKS") else {
        eprintln!("TROVEPS_PRIVATE_PRODUCT_BOOKS is not set; skipped");
        return;
    };
    let books = ProductBooks::load(&path).expect("the product books load");
    let summary = books.summary().clone();
    eprintln!("product books: {summary}");
    assert!(summary.books >= 1 && summary.class_products > 0);

    let book = books.book(CLASS_PAGE);
    let doc = binfab::parse_sections(&book);
    assert!(doc.is_complete(), "the rendered class page parses");
    let root = doc.root().expect("a root");
    let products = root.items(1).expect("products");
    let mut priced_at_zero = 0;
    let mut class_products = 0;
    let mut active_with_price = 0;
    let mut stems = HashSet::new();
    for product in products {
        let first = &product.as_sections().expect("an object")[0];
        let prices = first.items(9).unwrap_or(&[]);
        let zero = prices.iter().all(|price| {
            price
                .as_object()
                .and_then(|p| p.get(1))
                .and_then(Value::as_varint)
                == Some(0)
        });
        priced_at_zero += usize::from(zero);
        let id = first.get(0).and_then(Value::as_bytes).unwrap_or_default();
        if let Some(stem) = books.class_of(id) {
            class_products += 1;
            stems.insert(stem.to_owned());
            let active = first.get(28).and_then(Value::as_varint).unwrap_or(0) == 0;
            active_with_price += usize::from(active && !prices.is_empty());
        }
    }
    let with_numbers = stems
        .iter()
        .filter(|stem| CLASS_NUMBERS.iter().any(|(_, known)| known == stem))
        .count();
    eprintln!(
        "class page: {} products, {priced_at_zero} with every price at 0; {class_products} \
         class products, {active_with_price} of them Active with a price; {} distinct classes, \
         {with_numbers} of them in the exe's class enum",
        products.len(),
        stems.len()
    );
    assert_eq!(priced_at_zero, products.len(), "every price is 0");
    assert_eq!(active_with_price, class_products, "every class is for sale");
    assert_eq!(with_numbers, stems.len(), "every class has a wire number");
    assert_eq!(class_products, summary.class_products);

    // Another category gets an empty book; what troved does not sell, the refusal form if the
    // file carries one.
    assert_eq!(
        books.book(b"ZQ_NO_SUCH_CATEGORY"),
        empty_book(b"ZQ_NO_SUCH_CATEGORY")
    );
    assert_eq!(
        books.refused(b"ZQ_NO_SUCH_PRODUCT").is_some(),
        summary.refusal_form
    );
    eprintln!("refusal form: {}", summary.refusal_form);
}

#[test]
fn the_real_class_templates_render_abilities_only_with_fresh_ids() {
    let Some(path) = env_path("TROVEPS_PRIVATE_CLASS_TEMPLATES") else {
        eprintln!("TROVEPS_PRIVATE_CLASS_TEMPLATES is not set; skipped");
        return;
    };
    let templates = ClassTemplates::load(&path).expect("the class templates load");
    let summary = templates.summary().clone();
    eprintln!("class templates: {summary}");
    assert!(summary.classes > 0);

    // The file's own id and ability ids, to look for after rendering.
    let mut own = 0u64;
    let mut template_ids = HashSet::new();
    for line in BufReader::new(std::fs::File::open(&path).unwrap()).lines() {
        let record: Json = serde_json::from_str(&line.unwrap()).unwrap();
        match record.get("type").and_then(Json::as_str) {
            Some("meta") => own = record["own_entity"].as_u64().unwrap(),
            Some("class") => {
                for component in record["components"].as_array().unwrap() {
                    template_ids.extend(
                        component["pointer_ids"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .filter_map(Json::as_i64),
                    );
                }
            }
            _ => {}
        }
    }

    let player = 1u64 << 33;
    let mut rendered_classes = 0;
    let mut abilities = 0;
    let mut left = 0;
    for class in 0..18 {
        let Some(template) = templates.get(class) else {
            continue;
        };
        let ids: Vec<u64> = (0..template.abilities() as u64)
            .map(|i| (1 << 40) + i)
            .collect();
        let bar = templates.render(class, player, &ids).expect("a bar");
        let walk = binfab::delta_pointers(&bar).expect("the bar walks as a delta");
        for pointer in &walk.pointers {
            match binfab::read_delta_pointer(&bar[pointer.payload.clone()]) {
                DeltaPointer::Null => {}
                DeltaPointer::Prefab { path, id, .. } => {
                    assert!(path.starts_with(b"abilities/"), "an ability prefab");
                    assert!(id >= 1 << 40, "a fresh id");
                    abilities += 1;
                }
                _ => panic!("a pointer that is no ability"),
            }
        }
        left += template_ids
            .iter()
            .filter(|id| {
                let mut encoded = Vec::new();
                varint::write_uleb(varint::zigzag(**id), &mut encoded);
                bar.windows(encoded.len()).any(|w| w == encoded)
            })
            .count();
        assert!(!bar.windows(8).any(|w| w == own.to_le_bytes()));
        rendered_classes += 1;
    }
    eprintln!(
        "rendered {rendered_classes} classes for a made-up player: {abilities} abilities with \
         fresh ids, {left} template ids still found as varints"
    );
    assert_eq!(rendered_classes, summary.classes);
    assert_eq!(abilities, summary.abilities);
    assert_eq!(left, 0, "no template ability id is left");
}

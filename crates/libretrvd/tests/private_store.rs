//! The store on the real file: the product books `trvcap product-books` cut
//! (`trv-product-books/1`) load, and the class page renders at 0 credits with every class for
//! sale and resolvable to a class of the exe's enum; and the class page trvd builds from its
//! class table compared with the captured one, product by product.
//!
//! The file comes from a private capture and stays outside the repository: the tests of it run
//! only when `TRV_PRIVATE_PRODUCT_BOOKS` names it, read it in place and print counts and field
//! numbers only. Their assertions name no value from the file: no product, key, price, currency or
//! class. Without the variable they print a note and skip. The comparison itself is also run on a
//! made-up captured page, every time.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use libretrv_content::binfab::{self, Element, Field, Object, Value};
use libretrv_entity::{FieldDef, FieldType, Schema};
use libretrvd::world::classes::CLASS_NUMBERS;
use libretrvd::world::content::{CLASS_PAGE, ClassPage, ProductBooks, StoreData, empty_book};

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from)
}

#[test]
fn the_real_product_books_sell_every_class_at_zero() {
    let Some(path) = env_path("TRV_PRIVATE_PRODUCT_BOOKS") else {
        eprintln!("TRV_PRIVATE_PRODUCT_BOOKS is not set; skipped");
        return;
    };
    let books = ProductBooks::load(&path).expect("the product books load");
    let summary = books.summary();
    eprintln!("product books: {summary}");
    assert!(summary.books >= 1 && summary.class_products > 0);

    let book = books.book(CLASS_PAGE.as_bytes());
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

    // Another category gets an empty book; what trvd does not sell, the refusal form if the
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

/// How the fields of one class compare between the captured page and the built one, by field
/// number: counts only.
#[derive(Default)]
struct Tally(BTreeMap<u64, [usize; 5]>);

/// The columns of a [`Tally`].
const AGREE: usize = 0;
const DIFFER: usize = 1;
const CAPTURED_DEFAULT: usize = 2;
const CAPTURED_ONLY: usize = 3;
const BUILT_ONLY: usize = 4;

impl Tally {
    /// Compares the fields of `captured` and `built`, objects of the class `class`.
    fn add(&mut self, captured: &Object<'_>, built: &Object<'_>, class: &str) {
        let def = Schema::get().class(class).expect("a class of the schema");
        let numbers: std::collections::BTreeSet<u64> = captured
            .fields
            .iter()
            .chain(&built.fields)
            .map(|f| f.number)
            .collect();
        for number in numbers {
            let column = match (captured.get(number), built.get(number)) {
                (Some(c), Some(b)) if encoded(c) == encoded(b) => AGREE,
                (Some(_), Some(_)) => DIFFER,
                (Some(c), None) => match def.field(0, number) {
                    Some(field) if holds_default(c, field) => CAPTURED_DEFAULT,
                    _ => CAPTURED_ONLY,
                },
                (None, _) => BUILT_ONLY,
            };
            self.0.entry(number).or_default()[column] += 1;
        }
    }

    /// The field numbers in a column.
    fn in_column(&self, column: usize) -> Vec<u64> {
        self.0
            .iter()
            .filter(|(_, counts)| counts[column] > 0)
            .map(|(number, _)| *number)
            .collect()
    }

    fn print(&self, what: &str) {
        for (number, counts) in &self.0 {
            eprintln!(
                "{what} f{number}: {} agree, {} differ, {} captured at the default, {} captured \
                 only, {} built only",
                counts[AGREE],
                counts[DIFFER],
                counts[CAPTURED_DEFAULT],
                counts[CAPTURED_ONLY],
                counts[BUILT_ONLY]
            );
        }
    }
}

fn encoded(value: &Value<'_>) -> Vec<u8> {
    let mut out = Vec::new();
    binfab::encode_value(value, &mut out);
    out
}

/// Whether `value` is what the client's constructor gives `field` anyway: its default, an empty
/// text or an empty container.
fn holds_default(value: &Value<'_>, field: &FieldDef) -> bool {
    let default = field.default.as_ref();
    match (field.kind, value) {
        (FieldType::Int | FieldType::Enum | FieldType::Uint, Value::Varint(_)) => {
            value.as_zigzag() == Some(default.and_then(|d| d.as_i64()).unwrap_or(0))
        }
        (FieldType::Bool, Value::Varint(raw)) => {
            (*raw != 0) == default.and_then(|d| d.as_bool()).unwrap_or(false)
        }
        (FieldType::String, Value::Bytes(text)) => text.is_empty(),
        (FieldType::Array | FieldType::Objectarray, Value::Vector { items, .. }) => {
            items.is_empty()
        }
        _ => false,
    }
}

/// The first section of each object of a vector, by its f0 (a product or entitlement id).
fn by_id<'v, 'a>(items: &'v [Value<'a>]) -> Vec<(&'a [u8], &'v Object<'a>)> {
    items
        .iter()
        .filter_map(|item| {
            let first = item.as_sections()?.first()?;
            Some((first.get(0)?.as_bytes()?, first))
        })
        .collect()
}

/// The captured page against the built one: counts, field numbers and yes or no only.
#[derive(Default)]
struct Comparison {
    /// The root fields of each, by number, and whether the categories agree.
    root_fields: [Vec<u64>; 2],
    category_agrees: bool,
    /// Products of each, and the built ones found in the captured book.
    products: [usize; 2],
    matched: usize,
    /// Whether the matched products come in the built page's order in the captured book.
    in_order: bool,
    product_fields: Tally,
    /// Entitlements of each, the built ones found, and those with as many grants.
    entitlements: [usize; 2],
    found: usize,
    same_count: usize,
    entitlement_fields: Tally,
    grant_fields: Tally,
}

impl Comparison {
    /// Compares the page `captured` with the page `built`, both `MTXMetadataBook` roots: the
    /// products and entitlements matched by their product id (f0).
    fn of(captured: &Object<'_>, built: &Object<'_>) -> Self {
        let numbers = |root: &Object<'_>| root.fields.iter().map(|f| f.number).collect();
        let mut out = Self {
            root_fields: [numbers(captured), numbers(built)],
            category_agrees: captured.get(0).map(encoded) == built.get(0).map(encoded),
            ..Self::default()
        };
        let captured_products = by_id(captured.items(1).unwrap_or(&[]));
        let built_products = by_id(built.items(1).unwrap_or(&[]));
        out.products = [captured_products.len(), built_products.len()];
        let mut positions = Vec::new();
        for (id, product) in &built_products {
            if let Some(position) = captured_products.iter().position(|(c, _)| c == id) {
                out.product_fields
                    .add(captured_products[position].1, product, "MTXProduct");
                positions.push(position);
            }
        }
        out.matched = positions.len();
        out.in_order = positions.windows(2).all(|pair| pair[0] < pair[1]);
        let captured_entitlements = by_id(captured.items(2).unwrap_or(&[]));
        let built_entitlements = by_id(built.items(2).unwrap_or(&[]));
        out.entitlements = [captured_entitlements.len(), built_entitlements.len()];
        for (id, entitlement) in &built_entitlements {
            let Some((_, official)) = captured_entitlements.iter().find(|(c, _)| c == id) else {
                continue;
            };
            out.found += 1;
            out.entitlement_fields
                .add(official, entitlement, "MTXEntitlement");
            let theirs = official.items(2).unwrap_or(&[]);
            let ours = entitlement.items(2).unwrap_or(&[]);
            out.same_count += usize::from(theirs.len() == ours.len());
            for (c, b) in theirs.iter().zip(ours) {
                if let (Some(c), Some(b)) = (c.as_object(), b.as_object()) {
                    out.grant_fields.add(c, b, "MTXGrant");
                }
            }
        }
        out
    }

    fn print(&self) {
        eprintln!(
            "root: captured fields {:?}, built fields {:?}, the categories agree: {}",
            self.root_fields[0], self.root_fields[1], self.category_agrees
        );
        eprintln!(
            "products: captured {}, built {}, {} of the built ones in the captured book, in the \
             built order there: {}",
            self.products[0], self.products[1], self.matched, self.in_order
        );
        self.product_fields.print("product");
        eprintln!(
            "entitlements: captured {}, built {}, {} of the built ones in the captured book, {} \
             of them with as many grants",
            self.entitlements[0], self.entitlements[1], self.found, self.same_count
        );
        self.entitlement_fields.print("entitlement");
        self.grant_fields.print("grant");
    }

    /// Every built product and entitlement is one of the captured page, and every field the built
    /// page writes agrees with the captured one; what it leaves out is only printed.
    fn check(&self) {
        assert!(self.category_agrees, "the categories agree");
        assert_eq!(self.matched, self.products[1], "every built product");
        assert_eq!(self.found, self.entitlements[1], "every built entitlement");
        assert_eq!(self.same_count, self.found, "as many grants");
        for (what, tally) in [
            ("product", &self.product_fields),
            ("entitlement", &self.entitlement_fields),
            ("grant", &self.grant_fields),
        ] {
            assert_eq!(
                tally.in_column(DIFFER),
                [0u64; 0],
                "{what} fields that differ"
            );
            assert_eq!(
                tally.in_column(BUILT_ONLY),
                [0u64; 0],
                "{what} fields only the built page writes"
            );
        }
    }
}

/// The class page trvd builds on the install: every class of the exe's enum, at the built-in
/// data's prices and in its order.
fn built_page() -> Vec<u8> {
    ClassPage::build(CLASS_NUMBERS, CLASS_PAGE, StoreData::builtin().class_page())
        .expect("the class page builds")
        .book(CLASS_PAGE.as_bytes())
}

#[test]
fn the_built_class_page_against_the_captured_one() {
    let Some(path) = env_path("TRV_PRIVATE_PRODUCT_BOOKS") else {
        eprintln!("TRV_PRIVATE_PRODUCT_BOOKS is not set; skipped");
        return;
    };
    // The captured page as trvd once served it: every price 0 and every class Active.
    let books = ProductBooks::load(&path).expect("the product books load");
    let captured_book = books.book(CLASS_PAGE.as_bytes());
    let captured = binfab::parse_sections(&captured_book);
    assert!(captured.is_complete(), "the captured page parses");
    let built_book = built_page();
    let built = binfab::parse_sections(&built_book);
    let comparison = Comparison::of(
        captured.root().expect("a root"),
        built.root().expect("a root"),
    );
    comparison.print();
    comparison.check();
}

#[test]
fn the_comparison_counts_what_a_captured_page_holds_besides() {
    // A made-up captured page: the built one in reverse order, each product with a list in f11
    // and an empty f14, and one more product that is no class.
    let built_book = built_page();
    let built = binfab::parse_sections(&built_book);
    let mut captured = built.clone();
    let Some(Value::Vector { items, .. }) = captured.sections[0]
        .fields
        .iter_mut()
        .find(|f| f.number == 1)
        .map(|f| &mut f.value)
    else {
        panic!("the products");
    };
    items.reverse();
    for item in items.iter_mut() {
        let Value::Object(product) = item else {
            panic!("a product");
        };
        let id = product.get(0).cloned().expect("an id");
        product.fields.push(Field {
            number: 11,
            value: Value::Vector {
                items: vec![id],
                element: Element::Scalar(0x8),
                header_extra: 0,
            },
        });
        product.fields.push(Field {
            number: 14,
            value: Value::Bytes(b""),
        });
    }
    items.push(Value::Object(Object {
        fields: vec![Field {
            number: 0,
            value: Value::Bytes(b"ZQ_BUNDLE"),
        }],
    }));
    let bytes = binfab::encode_document(&captured);
    let captured = binfab::parse_sections(&bytes);
    assert!(captured.is_complete());
    let comparison = Comparison::of(captured.root().unwrap(), built.root().unwrap());
    comparison.print();
    assert!(comparison.category_agrees);
    assert_eq!((comparison.products, comparison.matched), ([19, 18], 18));
    assert!(!comparison.in_order);
    let fields = &comparison.product_fields;
    assert_eq!(
        fields.in_column(AGREE),
        [0, 1, 2, 3, 8, 9, 20, 28, 33, 42, 44]
    );
    assert_eq!(fields.in_column(CAPTURED_ONLY), [11]);
    assert_eq!(fields.in_column(CAPTURED_DEFAULT), [14]);
    assert_eq!(fields.0[&11][CAPTURED_ONLY], 18);
    assert_eq!(
        (
            comparison.entitlements,
            comparison.found,
            comparison.same_count
        ),
        ([18, 18], 18, 18)
    );
    assert_eq!(comparison.entitlement_fields.in_column(AGREE), [0, 1, 2]);
    assert_eq!(comparison.grant_fields.in_column(AGREE), [0, 1, 2, 3]);
    comparison.check();

    // A field the built page writes otherwise than the captured one is a difference.
    let mut other = binfab::parse_sections(&bytes);
    let Some(Value::Vector { items, .. }) = other.sections[0]
        .fields
        .iter_mut()
        .find(|f| f.number == 1)
        .map(|f| &mut f.value)
    else {
        panic!("the products");
    };
    let Some(Value::Object(product)) = items.first_mut() else {
        panic!("a product");
    };
    for field in &mut product.fields {
        if field.number == 33 {
            field.value = Value::Bytes(b"ZQC");
        }
    }
    let comparison = Comparison::of(other.root().unwrap(), built.root().unwrap());
    assert_eq!(comparison.product_fields.in_column(DIFFER), [33]);
}

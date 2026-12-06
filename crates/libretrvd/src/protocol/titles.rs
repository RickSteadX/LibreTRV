//! A player's titles, component 0x80A, and its name colours, the own section's fields 25 and 29.
//!
//! FACT (the 103-457 exe):
//! - 0x80A field 0 lists the titles the player owns, owner only, each the world `TitleService`'s
//!   entry with the player's favourite (5) and new (6) flags (`FUN_1401c41d0`, the Titles window;
//!   [`libretrv_content::tables::Title::element`]);
//! - fields 1 and 2 are `{0: id}`, the prefix and the suffix worn, which every client shows on the
//!   name, looked up in its own `TitleService` (`FUN_1401c41d0`, `FUN_140165810`, `FUN_1405e94d0`,
//!   `FUN_1405e9520`);
//! - the own section's field 25 maps a `KPlayerTitleColorType` to `{0: type, 1: timepoint}`, the
//!   colour held until then, and field 29 is the colour the player prefers, which the client
//!   shows while field 25 holds it unexpired (`FUN_1401c2190`, `FUN_1408cef70`); both are seen by
//!   every client (flags 0x120).

use libretrv_content::binfab::{
    self, COMPOSITE_TERMINATOR, END, Element, Field, Object, Value, index_token,
};
use libretrv_content::tables::text_object;
use libretrv_content::varint::{write_uleb, zigzag};

/// The titles component.
pub const TITLES_COMPONENT: u64 = 0x80a;
/// The world `TitleService`'s titles component, which lists every title.
pub const TITLE_SERVICE_COMPONENT: u64 = 0x80c;
/// The own section's field of the name colours held.
const NAME_COLOURS_FIELD: u64 = 25;
/// The own section's field of the name colour preferred.
const NAME_COLOUR_FIELD: u64 = 29;
/// The name colour of no choice: the client's default (FACT, field 29's default).
pub const NO_NAME_COLOUR: i64 = -1;

/// A 0x80A body: the titles owned as `elements` (each [`libretrv_content::tables::Title::element`]),
/// then `prefix` and `suffix` worn, "" for none (module docs). Every field is written, so as an
/// update it replaces what the client held.
#[must_use]
pub fn titles_body(elements: &[Vec<u8>], prefix: &str, suffix: &str) -> Vec<u8> {
    let mut out = Vec::new();
    write_uleb(Element::Composite(3).token(0), &mut out);
    write_uleb(Element::Composite(2).token(elements.len() as u64), &mut out);
    write_uleb(0, &mut out);
    for (at, element) in elements.iter().enumerate() {
        write_uleb(index_token(at as u64), &mut out);
        out.extend_from_slice(element);
    }
    write_uleb(COMPOSITE_TERMINATOR, &mut out);
    for (number, id) in [(1, prefix), (2, suffix)] {
        let value = Value::Object(text_object(id));
        binfab::encode_field(&Field { number, value }, &mut out);
    }
    write_uleb(END, &mut out);
    out
}

/// Appends the own section's field 25, the name colours held, each `(type, until)` (Unix
/// milliseconds); with `all` false, as a built entity writes it, nothing when it holds none.
pub fn write_held_colours(colours: &[(i64, i64)], all: bool, out: &mut Vec<u8>) {
    if all || !colours.is_empty() {
        let entry = |&(colour, until): &(i64, i64)| {
            let fields = vec![
                Field {
                    number: 0,
                    value: Value::Varint(zigzag(colour)),
                },
                Field {
                    number: 1,
                    value: Value::Object(Object {
                        fields: vec![Field {
                            number: 0,
                            value: Value::Fixed64(until as u64),
                        }],
                    }),
                },
            ];
            (colour.unsigned_abs(), Value::Object(Object { fields }))
        };
        let value = Value::Map {
            entries: colours.iter().map(entry).collect(),
            element: Element::Composite(2),
            header_extra: 0,
        };
        binfab::encode_field(
            &Field {
                number: NAME_COLOURS_FIELD,
                value,
            },
            out,
        );
    }
}

/// Appends the own section's field 29, the name colour preferred; with `all` false, nothing for
/// [`NO_NAME_COLOUR`]. It follows fields 25 to 28.
pub fn write_preferred_colour(preferred: i64, all: bool, out: &mut Vec<u8>) {
    if all || preferred != NO_NAME_COLOUR {
        write_uleb(Element::Scalar(0).token(NAME_COLOUR_FIELD), out);
        write_uleb(zigzag(preferred), out);
    }
}

/// An update of the entity's own fields (0x00) that sets its name colours (module docs): an empty
/// base section, then fields 25 and 29.
#[must_use]
pub fn name_colours_update(colours: &[(i64, i64)], preferred: i64) -> Vec<u8> {
    let mut out = vec![END as u8];
    write_held_colours(colours, true, &mut out);
    write_preferred_colour(preferred, true, &mut out);
    out.push(END as u8);
    out
}

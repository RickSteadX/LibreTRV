//! Generates Rust message codecs from the `protocol/` YAML schema sets.
//!
//! One module per schema set: a struct per message (typed fields, `Option` for optional, `Vec` for
//! repeated, `Secret<String>` for secret and personal text, `Blob` for blobs, `F32Bits` and `F64Bits`
//! for floats and doubles, `u8` for bytes, `ResultValue` for results, the embedded message's struct for
//! a wire-23 `struct` field (`RawMessage` when the schema does not name its type), `Vec` of the item
//! type for a wire-31 `list`, `unknown_fields` for the rest) implementing `trove_codec::FieldSet` and,
//! for types with an id, `trove_codec::Message`. Each envelope gets an `Inner` enum with `inner` and
//! `inner_with`; `AnyMessage` comes with `decode_any`, `decode_any_with` and `decode_any_owned`; enums
//! get constants; `HINTS` names every Float and Result field for the hinted parsers; the `net_events`
//! module holds the set's net events. Debug output masks sensitive fields. The output is deterministic
//! (schema order is sorted by name) and formatted with prettyplease.
//!
//! Decoding (`FieldSet::from_source`) reads the fields a type names from a `trove_codec::FieldSource`.
//! It hands the rest to `FieldSource::into_unknown` with the table of numbers the type names, so an
//! owned source keeps its unknown fields without copying them. A field with a schema `default` that is
//! absent takes the default; the generated `Default` impl uses it too, and encoding writes the field
//! whatever it holds. Nested structs, embedded structs, list items and envelope inner messages are
//! decoded through the caller's `trove_codec::FieldBudget`, which enforces `trove_codec::ParseLimits`;
//! an envelope's payload is parsed with the set's `HINTS`.
//!
//! `crates/trove-codec/build.rs` runs it at build time: [`generate_set`] gives a module's items and
//! [`module_doc`] its text, which `crates/trove-codec/src/generated/mod.rs` puts on the `mod` item.

use std::collections::{BTreeMap, BTreeSet};

use heck::{ToShoutySnakeCase, ToUpperCamelCase};
use proc_macro2::{Ident, Span, TokenStream};
use quote::{format_ident, quote};
use trove_schema::{
    Connection, ConstValue, DefaultValue, Direction, EnumDef, FieldDef, FieldKind, ForceWire,
    MessageDef, MessageRole, NetEventDef, ParamKind, SchemaSet, Sensitivity, TypeDef,
};

/// First line of every generated file.
pub const HEADER: &str = "// @generated at build time by crates/trove-codec/build.rs; do not edit.";

/// Why code could not be generated.
#[derive(Debug, thiserror::Error)]
pub enum GenError {
    /// The schema set cannot be turned into Rust (a name collision, a reserved word).
    #[error("schema set {set}: {message}")]
    Schema {
        /// Set name.
        set: String,
        /// What is wrong.
        message: String,
    },
    /// The generator produced tokens that do not parse (a generator bug).
    #[error("generated code for {set} does not parse: {message}")]
    Syntax {
        /// Set name.
        set: String,
        /// The parser's message.
        message: String,
    },
}

/// Rust module name of a schema set: `p1-103-453` gives `p1_103_453`.
pub fn module_name(set_name: &str) -> String {
    let name: String = set_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    if name.starts_with(|c: char| c.is_ascii_digit()) {
        format!("set_{name}")
    } else {
        name
    }
}

/// Rust type name of a message: `AUTH_LOGIN` gives `AuthLogin`.
pub fn type_name(message_name: &str) -> String {
    message_name.to_upper_camel_case()
}

/// Generates the items of one schema set's module, to be included in a `mod` item that carries
/// [`module_doc`] (`include!` refuses inner `//!` docs).
pub fn generate_set(set: &SchemaSet) -> Result<String, GenError> {
    let generator = Generator { set };
    let tokens = generator.module()?;
    let file: syn::File = syn::parse2(tokens).map_err(|err| GenError::Syntax {
        set: set.name().to_owned(),
        message: err.to_string(),
    })?;
    let body = prettyplease::unparse(&file);
    Ok(format!(
        "{HEADER}\n// Source: protocol/schemas/{}/ (regenerated when the YAML changes).\n\n{body}",
        set.name()
    ))
}

/// The doc text of one schema set's module (Markdown, for a `#[doc]` on its `mod` item).
pub fn module_doc(set: &SchemaSet) -> String {
    let set_name = set.name();
    let meta = set.meta();
    let mut doc = format!(
        "Message types of schema set `{set_name}`.\n\n{}",
        doc_text(&meta.description)
    );
    // The set's source names the prior art (and its license) the layouts derive from.
    if !meta.source.is_empty() {
        doc.push_str(&format!("\n\nSource: {}", doc_text(&meta.source)));
    }
    doc.push_str(&format!(
        "\n\nGenerated at build time from `protocol/schemas/{set_name}/` by `crates/trove-codec/build.rs`.\n"
    ));
    doc
}

struct Generator<'a> {
    set: &'a SchemaSet,
}

/// What the generator needs to know about one field.
struct FieldGen {
    ident: Ident,
    num: u32,
    name: String,
    base_ty: TokenStream,
    decode: TokenStream,
    encode: Box<dyn Fn(TokenStream) -> TokenStream>,
    default: TokenStream,
    needs_manual_default: bool,
    optional: bool,
    repeated: bool,
    sensitive: Sensitivity,
    /// Whether a sensitive value prints as one placeholder (`Hidden`) rather than through `Masked`.
    hidden: bool,
    /// Whether the decode code refers to the message-name constant `M`.
    uses_name: bool,
    /// For a field with a schema default: the method call that takes it for an absent field
    /// (`.unwrap_or(...)` on the decoded `Option`).
    fill: Option<TokenStream>,
    doc: String,
}

/// What the generator needs to know about a value of one kind without its tag: a list item, or the
/// value of a field of kind `f64`, `struct` or `list`.
struct ValueGen {
    /// The Rust type.
    ty: TokenStream,
    /// Decodes the value the given expression (a `&RawValue`) refers to, as a `Result`; `M` and
    /// `__budget` are in scope.
    decode: Box<dyn Fn(TokenStream) -> TokenStream>,
    /// Encodes the Rust value the given expression refers to as a `RawValue`.
    encode: Box<dyn Fn(TokenStream) -> TokenStream>,
    /// The default value of a required field.
    default: TokenStream,
    /// Whether that default cannot come from `#[derive(Default)]`.
    needs_manual_default: bool,
}

fn g() -> TokenStream {
    quote!(::trove_codec::__gen)
}

/// Escapes text for a doc comment (rustdoc reads `<x>` as HTML and `[x]` as a link).
fn doc_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '<' | '>' | '[' | ']') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// One `#[doc]` attribute per line, so that the output reads as `///` comments.
fn doc_attrs(text: &str) -> TokenStream {
    let lines = text.lines().map(|line| {
        let line = if line.is_empty() {
            String::new()
        } else {
            format!(" {line}")
        };
        quote!(#[doc = #line])
    });
    quote!(#(#lines)*)
}

fn connection_text(connection: Connection) -> &'static str {
    match connection {
        Connection::As => "the AS connection",
        Connection::World => "the world connection",
        Connection::Mapdata => "the mapdata connection",
        Connection::Any => "every connection",
        Connection::Unknown => "an unknown connection",
    }
}

fn hex_id(id: u32) -> syn::LitInt {
    syn::LitInt::new(
        &format!("0x{:04X}_{:04X}", id >> 16, id & 0xFFFF),
        Span::call_site(),
    )
}

/// The bits of a float (`digits` 8) or a double (`digits` 16) as a hex literal in groups of four.
fn hex_bits(bits: u64, digits: usize) -> syn::LitInt {
    let hex = format!("{bits:0digits$X}");
    let groups: Vec<&str> = (0..hex.len())
        .step_by(4)
        .filter_map(|at| hex.get(at..at + 4))
        .collect();
    syn::LitInt::new(&format!("0x{}", groups.join("_")), Span::call_site())
}

/// A pattern matching the field numbers `nums`: each run of three or more consecutive numbers as a
/// range (`3..=5`), the others one by one, joined by `|`. Clippy's `manual_range_patterns` refuses
/// an or-pattern of numbers that together form one range of three or more.
fn field_pattern(nums: &BTreeSet<u32>) -> TokenStream {
    let mut runs: Vec<(u32, u32)> = Vec::new();
    for &num in nums {
        match runs.last_mut() {
            Some((_, end)) if end.checked_add(1) == Some(num) => *end = num,
            _ => runs.push((num, num)),
        }
    }
    let literal = proc_macro2::Literal::u32_unsuffixed;
    let alternatives = runs.into_iter().flat_map(|(start, end)| {
        if end - start >= 2 {
            let (start, end) = (literal(start), literal(end));
            vec![quote!(#start..=#end)]
        } else {
            (start..=end)
                .map(|num| {
                    let num = literal(num);
                    quote!(#num)
                })
                .collect()
        }
    });
    quote!(#(#alternatives)|*)
}

/// The variant name of a net-event parameter kind, for generated code.
fn param_kind_ident(kind: ParamKind) -> Ident {
    let name = match kind {
        ParamKind::Int => "Int",
        ParamKind::Uint => "Uint",
        ParamKind::UintOrBool => "UintOrBool",
        ParamKind::Bool => "Bool",
        ParamKind::Int64 => "Int64",
        ParamKind::String => "String",
        ParamKind::Float => "Float",
        ParamKind::Double => "Double",
        ParamKind::Vec3f => "Vec3f",
        ParamKind::Vec3i => "Vec3i",
        ParamKind::Quaternion => "Quaternion",
        ParamKind::Color4 => "Color4",
        ParamKind::Matrix => "Matrix",
        ParamKind::Result => "Result",
        ParamKind::ListInt => "ListInt",
        ParamKind::ListString => "ListString",
        ParamKind::ListInt64 => "ListInt64",
        ParamKind::ListIntString => "ListIntString",
        ParamKind::ListIntInt64 => "ListIntInt64",
    };
    Ident::new(name, Span::call_site())
}

/// The constant name of a net event in `net_events::names`: `SetRotationLocal` gives
/// `SET_ROTATION_LOCAL`. `None` when the name gives no ASCII identifier.
fn net_event_const(name: &str) -> Option<String> {
    let ident = name.to_shouty_snake_case();
    let ident = if ident.starts_with(|c: char| c.is_ascii_digit()) {
        format!("EVENT_{ident}")
    } else {
        ident
    };
    (ident.is_ascii() && syn::parse_str::<Ident>(&ident).is_ok()).then_some(ident)
}

fn int_lit(value: i128) -> TokenStream {
    let abs = syn::LitInt::new(&value.unsigned_abs().to_string(), Span::call_site());
    if value < 0 {
        quote!(-#abs)
    } else {
        quote!(#abs)
    }
}

fn direction_text(direction: Direction) -> &'static str {
    match direction {
        Direction::C2s => "client to server",
        Direction::S2c => "server to client",
        Direction::Both => "both directions",
        Direction::Unknown => "direction unknown",
    }
}

impl Generator<'_> {
    fn err(&self, message: impl Into<String>) -> GenError {
        GenError::Schema {
            set: self.set.name().to_owned(),
            message: message.into(),
        }
    }

    fn field_ident(&self, msg: &MessageDef, name: &str) -> Result<Ident, GenError> {
        if syn::parse_str::<Ident>(name).is_ok() {
            return Ok(Ident::new(name, Span::call_site()));
        }
        if matches!(name, "self" | "super" | "crate" | "_") {
            return Err(self.err(format!(
                "{}.{name}: `{name}` cannot be a Rust field name",
                msg.name
            )));
        }
        Ok(Ident::new_raw(name, Span::call_site()))
    }

    fn type_ident(name: &str) -> Ident {
        format_ident!("{}", type_name(name))
    }

    fn module(&self) -> Result<TokenStream, GenError> {
        self.check_names()?;
        let mut items = Vec::new();
        for msg in self.set.messages() {
            items.push(self.message(msg)?);
            if msg.envelope.is_some() {
                items.push(self.envelope(msg)?);
            }
        }
        items.push(self.any_message());
        items.push(self.enums());
        items.push(self.hints());
        items.push(self.net_events()?);
        Ok(quote! {
            #(#items)*
        })
    }

    fn check_names(&self) -> Result<(), GenError> {
        let mut seen = BTreeSet::new();
        let mut claim = |name: String, what: &str| {
            if seen.insert(name.clone()) {
                Ok(())
            } else {
                Err(self.err(format!(
                    "{what} `{name}` collides with another generated type"
                )))
            }
        };
        claim("AnyMessage".to_owned(), "type")?;
        claim("Hints".to_owned(), "type")?;
        for msg in self.set.messages() {
            claim(type_name(&msg.name), "message type")?;
            if msg.envelope.is_some() {
                claim(format!("{}Inner", type_name(&msg.name)), "envelope enum")?;
            }
        }
        Ok(())
    }

    fn field(&self, msg: &MessageDef, fd: &FieldDef) -> Result<FieldGen, GenError> {
        let g = g();
        let ident = self.field_ident(msg, &fd.name)?;
        let name = fd.name.clone();
        let num = proc_macro2::Literal::u32_unsuffixed(fd.num);
        let secret_text = matches!(fd.sensitive, Sensitivity::Secret | Sensitivity::Personal);
        let force = match fd.force_wire {
            Some(ForceWire::Varint) => quote!(::core::option::Option::Some(#g::ForceWire::Varint)),
            Some(ForceWire::Zigzag) => quote!(::core::option::Option::Some(#g::ForceWire::Zigzag)),
            None => quote!(::core::option::Option::None),
        };
        let mut needs_manual_default = false;
        let (base_ty, decode, encode, default): (
            TokenStream,
            TokenStream,
            Box<dyn Fn(TokenStream) -> TokenStream>,
            TokenStream,
        ) = match &fd.kind {
            FieldKind::Int { ty, .. } => {
                let ty = format_ident!("{}", ty.as_str());
                let default = match &fd.const_value {
                    Some(ConstValue::Int(v)) if *v != 0 => {
                        needs_manual_default = true;
                        int_lit(*v)
                    }
                    _ => quote!(0),
                };
                let g2 = g.clone();
                (
                    quote!(#ty),
                    quote!(#g::int::<#ty>(M, #name, __field)?),
                    Box::new(move |v| quote!(#g2::int_field(#num, *#v, #force))),
                    default,
                )
            }
            FieldKind::Bool => {
                let default = match &fd.const_value {
                    Some(ConstValue::Bool(true)) => {
                        needs_manual_default = true;
                        quote!(true)
                    }
                    _ => quote!(false),
                };
                let g2 = g.clone();
                (
                    quote!(bool),
                    quote!(#g::boolean(M, #name, __field)?),
                    Box::new(move |v| quote!(#g2::bool_field(#num, *#v))),
                    default,
                )
            }
            FieldKind::String => {
                let constant = match &fd.const_value {
                    Some(ConstValue::Str(s)) => {
                        needs_manual_default = true;
                        Some(s.clone())
                    }
                    _ => None,
                };
                let g2 = g.clone();
                if secret_text {
                    let default = match constant {
                        Some(s) => quote!(#g::Secret::new(::std::string::String::from(#s))),
                        None => quote!(::core::default::Default::default()),
                    };
                    (
                        quote!(#g::Secret<::std::string::String>),
                        quote!(#g::secret_text(M, #name, __field)?),
                        Box::new(move |v| quote!(#g2::bytes_field(#num, #v.expose().as_bytes()))),
                        default,
                    )
                } else {
                    let default = match constant {
                        Some(s) => quote!(::std::string::String::from(#s)),
                        None => quote!(::std::string::String::new()),
                    };
                    (
                        quote!(::std::string::String),
                        quote!(#g::text(M, #name, __field)?),
                        Box::new(move |v| quote!(#g2::bytes_field(#num, #v.as_bytes()))),
                        default,
                    )
                }
            }
            FieldKind::Bytes => {
                let constant = match &fd.const_value {
                    Some(ConstValue::Bytes(bytes)) => {
                        needs_manual_default = true;
                        Some(bytes.iter().map(|b| proc_macro2::Literal::u8_suffixed(*b)))
                    }
                    _ => None,
                };
                let g2 = g.clone();
                if secret_text {
                    let default = match constant {
                        Some(bytes) => quote!(#g::Secret::new(::std::vec![#(#bytes),*])),
                        None => quote!(::core::default::Default::default()),
                    };
                    (
                        quote!(#g::Secret<::std::vec::Vec<u8>>),
                        quote!(#g::secret_bytes(M, #name, __field)?),
                        Box::new(move |v| quote!(#g2::bytes_field(#num, #v.expose()))),
                        default,
                    )
                } else {
                    let default = match constant {
                        Some(bytes) => quote!(#g::Bytes::from_static(&[#(#bytes),*])),
                        None => quote!(#g::Bytes::new()),
                    };
                    (
                        quote!(#g::Bytes),
                        quote!(#g::bytes(M, #name, __field)?),
                        Box::new(move |v| quote!(#g2::shared_bytes_field(#num, #v))),
                        default,
                    )
                }
            }
            FieldKind::Message { name: nested } => {
                let nested_ty = Self::type_ident(nested);
                let g2 = g.clone();
                (
                    quote!(#nested_ty),
                    quote!(#g::nested::<#nested_ty>(M, #name, __field, __budget)?),
                    Box::new(move |v| quote!(#g2::nested_field(#num, #v))),
                    quote!(::core::default::Default::default()),
                )
            }
            FieldKind::Blob { codec } => {
                needs_manual_default = true;
                let g2 = g.clone();
                (
                    quote!(#g::Blob),
                    quote!(#g::blob(M, #name, #codec, __field)?),
                    Box::new(move |v| quote!(#g2::shared_bytes_field(#num, &#v.bytes))),
                    quote!(#g::Blob::new(#codec, #g::Bytes::new())),
                )
            }
            FieldKind::EnvelopePayload => {
                let g2 = g.clone();
                (
                    quote!(#g::EnvelopePayload),
                    quote!(#g::envelope_payload(M, #name, __field)?),
                    Box::new(move |v| quote!(#g2::shared_bytes_field(#num, &#v.0))),
                    quote!(#g::EnvelopePayload::empty()),
                )
            }
            FieldKind::Any => {
                let g2 = g.clone();
                (
                    quote!(#g::RawValue),
                    quote!(__field.value.clone()),
                    Box::new(move |v| quote!(#g2::any_field(#num, #v))),
                    quote!(#g::RawValue::Zero),
                )
            }
            FieldKind::F32
            | FieldKind::F64
            | FieldKind::Byte
            | FieldKind::Result
            | FieldKind::Struct { .. }
            | FieldKind::List { .. } => {
                let value = self.value(msg, &fd.name, &fd.kind, fd.sensitive)?;
                needs_manual_default = value.needs_manual_default;
                let decode = (value.decode)(quote!(&__field.value));
                let decode = quote!(#decode?);
                let encode_value = value.encode;
                let g2 = g.clone();
                (
                    value.ty,
                    decode,
                    Box::new(move |v| {
                        let raw = encode_value(v);
                        quote!(#g2::RawField::new(#num, #raw))
                    }),
                    value.default,
                )
            }
        };
        // A schema default is what an absent field holds, and the generated `Default` starts from it.
        let mut default = default;
        let mut fill = None;
        if let Some(value) = &fd.default {
            let (expr, copy) = self.default_value(msg, fd, value)?;
            fill = Some(if value.is_zero() {
                quote!(.unwrap_or_default())
            } else if copy {
                quote!(.unwrap_or(#expr))
            } else {
                quote!(.unwrap_or_else(|| #expr))
            });
            if !value.is_zero() {
                needs_manual_default = true;
                default = expr;
            }
        }
        if fd.optional || fd.repeated {
            needs_manual_default = false;
        }
        let mut doc = format!("Field {}: {}", fd.num, describe_kind(&fd.kind));
        if fd.repeated {
            doc.push_str(", repeated");
        } else if fd.optional {
            doc.push_str(", optional");
        }
        if fd.sensitive != Sensitivity::None {
            doc.push_str(&format!(", {} (masked in Debug)", fd.sensitive));
        }
        if let Some(ForceWire::Varint) = fd.force_wire {
            doc.push_str(", always sent as wire 3");
        }
        if let Some(ForceWire::Zigzag) = fd.force_wire {
            doc.push_str(", always sent as wire 2");
        }
        doc.push('.');
        if let Some(c) = &fd.const_value {
            if fd.optional {
                doc.push_str(&format!(
                    " Constant {c} whenever the field is sent (the notes say where it was seen); the \
                     default leaves it out."
                ));
            } else {
                doc.push_str(&format!(
                    " Constant {c} (the notes say where it was seen), the default here."
                ));
            }
        }
        if let Some(d) = &fd.default {
            doc.push_str(&format!(
                " Default {d}, which an absent field holds (the client's writer leaves a field out when \
                 it holds its default)."
            ));
        }
        if !fd.notes.is_empty() {
            doc.push_str("\n\n");
            doc.push_str(&doc_text(&fd.notes));
        }
        let uses_name = !matches!(fd.kind, FieldKind::Any) || !(fd.optional || fd.repeated);
        // A sensitive struct or list prints one placeholder per value, whatever it holds.
        let hidden = matches!(fd.kind, FieldKind::Struct { .. } | FieldKind::List { .. });
        Ok(FieldGen {
            ident,
            num: fd.num,
            name,
            base_ty,
            decode,
            encode,
            default,
            needs_manual_default,
            optional: fd.optional,
            repeated: fd.repeated,
            sensitive: fd.sensitive,
            hidden,
            uses_name,
            fill,
            doc,
        })
    }

    /// The Rust value of `value`, the schema default of field `fd`, and whether the field's type is
    /// `Copy` (so that an absent field takes it with `unwrap_or` rather than `unwrap_or_else`).
    fn default_value(
        &self,
        msg: &MessageDef,
        fd: &FieldDef,
        value: &DefaultValue,
    ) -> Result<(TokenStream, bool), GenError> {
        let g = g();
        let secret_text = matches!(fd.sensitive, Sensitivity::Secret | Sensitivity::Personal);
        let bytes = |b: &[u8]| {
            let b = b.iter().map(|b| proc_macro2::Literal::u8_suffixed(*b));
            quote!(#(#b),*)
        };
        Ok(match (&fd.kind, value) {
            (FieldKind::Int { .. }, DefaultValue::Int(v)) => (int_lit(*v), true),
            (FieldKind::Bool, DefaultValue::Bool(b)) => (quote!(#b), true),
            (FieldKind::Byte, DefaultValue::Byte(v)) => {
                let v = proc_macro2::Literal::u8_unsuffixed(*v);
                (quote!(#v), true)
            }
            (FieldKind::F32, DefaultValue::F32(bits)) => {
                let bits = hex_bits(u64::from(*bits), 8);
                (quote!(#g::F32Bits::from_bits(#bits)), true)
            }
            (FieldKind::F64, DefaultValue::F64(bits)) => {
                let bits = hex_bits(*bits, 16);
                (quote!(#g::F64Bits::from_bits(#bits)), true)
            }
            (FieldKind::String, DefaultValue::Str(s)) if secret_text => (
                quote!(#g::Secret::new(::std::string::String::from(#s))),
                false,
            ),
            (FieldKind::String, DefaultValue::Str(s)) => {
                (quote!(::std::string::String::from(#s)), false)
            }
            (FieldKind::Bytes, DefaultValue::Bytes(b)) if secret_text => {
                let b = bytes(b);
                (quote!(#g::Secret::new(::std::vec![#b])), false)
            }
            (FieldKind::Bytes, DefaultValue::Bytes(b)) => {
                let b = bytes(b);
                (quote!(#g::Bytes::from_static(&[#b])), false)
            }
            _ => {
                return Err(self.err(format!(
                    "{}.{}: default {value} does not fit kind {}",
                    msg.name,
                    fd.name,
                    fd.kind.name()
                )));
            }
        })
    }

    /// The value-level code of `kind` for field `field` of `msg`, whose sensitivity is `sensitive`.
    fn value(
        &self,
        msg: &MessageDef,
        field: &str,
        kind: &FieldKind,
        sensitive: Sensitivity,
    ) -> Result<ValueGen, GenError> {
        let g = g();
        let name = proc_macro2::Literal::string(field);
        let secret_text = matches!(sensitive, Sensitivity::Secret | Sensitivity::Personal);
        let value = |ty: TokenStream,
                     decode: Box<dyn Fn(TokenStream) -> TokenStream>,
                     encode: Box<dyn Fn(TokenStream) -> TokenStream>,
                     default: TokenStream| ValueGen {
            ty,
            decode,
            encode,
            default,
            needs_manual_default: false,
        };
        let (g1, g2) = (g.clone(), g.clone());
        Ok(match kind {
            FieldKind::Int { ty, .. } => {
                let ty = format_ident!("{}", ty.as_str());
                let ty2 = ty.clone();
                value(
                    quote!(#ty),
                    Box::new(move |v| quote!(#g1::int_from::<#ty2>(M, #name, #v))),
                    Box::new(move |v| quote!(#g2::int_raw(*#v, ::core::option::Option::None))),
                    quote!(0),
                )
            }
            FieldKind::Bool => value(
                quote!(bool),
                Box::new(move |v| quote!(#g1::boolean_from(M, #name, #v))),
                Box::new(move |v| quote!(#g2::bool_raw(*#v))),
                quote!(false),
            ),
            FieldKind::String if secret_text => value(
                quote!(#g::Secret<::std::string::String>),
                Box::new(move |v| quote!(#g1::secret_text_from(M, #name, #v))),
                Box::new(move |v| quote!(#g2::bytes_raw(#v.expose().as_bytes()))),
                quote!(::core::default::Default::default()),
            ),
            FieldKind::String => value(
                quote!(::std::string::String),
                Box::new(move |v| quote!(#g1::text_from(M, #name, #v))),
                Box::new(move |v| quote!(#g2::bytes_raw(#v.as_bytes()))),
                quote!(::std::string::String::new()),
            ),
            FieldKind::Bytes if secret_text => value(
                quote!(#g::Secret<::std::vec::Vec<u8>>),
                Box::new(move |v| quote!(#g1::secret_bytes_from(M, #name, #v))),
                Box::new(move |v| quote!(#g2::bytes_raw(#v.expose()))),
                quote!(::core::default::Default::default()),
            ),
            FieldKind::Bytes => value(
                quote!(#g::Bytes),
                Box::new(move |v| quote!(#g1::bytes_from(M, #name, #v))),
                Box::new(move |v| quote!(#g2::shared_bytes_raw(#v))),
                quote!(#g::Bytes::new()),
            ),
            FieldKind::Message { name: nested } => {
                let nested = Self::type_ident(nested);
                value(
                    quote!(#nested),
                    Box::new(move |v| quote!(#g1::nested_from::<#nested>(M, #name, #v, __budget))),
                    Box::new(move |v| quote!(#g2::nested_raw(#v))),
                    quote!(::core::default::Default::default()),
                )
            }
            FieldKind::Blob { codec } => {
                let codec = codec.clone();
                let codec2 = codec.clone();
                ValueGen {
                    needs_manual_default: true,
                    ..value(
                        quote!(#g::Blob),
                        Box::new(move |v| quote!(#g1::blob_from(M, #name, #codec, #v))),
                        Box::new(move |v| quote!(#g2::shared_bytes_raw(&#v.bytes))),
                        quote!(#g::Blob::new(#codec2, #g::Bytes::new())),
                    )
                }
            }
            FieldKind::F32 => value(
                quote!(#g::F32Bits),
                Box::new(move |v| quote!(#g1::f32_from(M, #name, #v))),
                Box::new(move |v| quote!(#g2::f32_raw(*#v))),
                quote!(#g::F32Bits::default()),
            ),
            FieldKind::F64 => value(
                quote!(#g::F64Bits),
                Box::new(move |v| quote!(#g1::f64_from(M, #name, #v))),
                Box::new(move |v| quote!(#g2::f64_raw(*#v))),
                quote!(#g::F64Bits::default()),
            ),
            FieldKind::Byte => value(
                quote!(u8),
                Box::new(move |v| quote!(#g1::byte_from(M, #name, #v))),
                Box::new(move |v| quote!(#g2::byte_raw(*#v))),
                quote!(0),
            ),
            FieldKind::Result => value(
                quote!(#g::ResultValue),
                Box::new(move |v| quote!(#g1::result_from(M, #name, #v))),
                Box::new(move |v| quote!(#g2::result_raw(#v))),
                quote!(::core::default::Default::default()),
            ),
            FieldKind::Struct {
                message: Some(embedded),
            } => {
                let embedded = Self::type_ident(embedded);
                value(
                    quote!(#embedded),
                    Box::new(
                        move |v| quote!(#g1::embedded_from::<#embedded>(M, #name, #v, __budget)),
                    ),
                    Box::new(move |v| quote!(#g2::embedded_raw(#v))),
                    quote!(::core::default::Default::default()),
                )
            }
            FieldKind::Struct { message: None } => ValueGen {
                needs_manual_default: true,
                ..value(
                    quote!(#g::RawMessage),
                    Box::new(move |v| quote!(#g1::raw_struct_from(M, #name, #v))),
                    Box::new(
                        move |v| quote!(#g2::RawValue::Struct(::core::clone::Clone::clone(#v))),
                    ),
                    quote!(#g::RawMessage::empty(0)),
                )
            },
            FieldKind::List { items } => {
                let item = self.value(msg, field, items, sensitive)?;
                let item_ty = item.ty;
                let decode_item = item.decode;
                let encode_item = item.encode;
                value(
                    quote!(::std::vec::Vec<#item_ty>),
                    Box::new(move |v| {
                        let decode = decode_item(quote!(__item));
                        quote!(#g1::list_from(M, #name, #v, __budget, |__item, __budget| #decode))
                    }),
                    Box::new(move |v| {
                        let encode = encode_item(quote!(__item));
                        quote! {
                            #g2::RawValue::List({
                                let mut __items = ::std::vec::Vec::with_capacity(#v.len());
                                for __item in #v {
                                    __items.push(#encode);
                                }
                                __items
                            })
                        }
                    }),
                    quote!(::std::vec::Vec::new()),
                )
            }
            FieldKind::Any => value(
                quote!(#g::RawValue),
                Box::new(|v| quote!(::core::result::Result::Ok(::core::clone::Clone::clone(#v)))),
                Box::new(|v| quote!(::core::clone::Clone::clone(#v))),
                quote!(#g::RawValue::Zero),
            ),
            FieldKind::EnvelopePayload => {
                return Err(self.err(format!(
                    "{}.{field}: an envelope payload has no value-level form",
                    msg.name
                )));
            }
        })
    }

    fn message_doc(&self, msg: &MessageDef) -> String {
        let ty: Option<&TypeDef> = self.set.type_by_name(&msg.name);
        let mut doc = match (msg.role, ty) {
            (MessageRole::TopLevel(id), Some(t)) => format!(
                "`{}` (type 0x{id:08X}), {} on {}.",
                msg.name,
                direction_text(t.direction),
                connection_text(t.connection)
            ),
            (MessageRole::Inner(id), Some(t)) => {
                let carried = self.set.messages().any(|m| {
                    m.envelope
                        .as_ref()
                        .is_some_and(|env| env.inner.contains(&msg.name))
                });
                let embedded = self.set.messages().any(|m| {
                    m.fields.iter().flat_map(|f| f.kind.with_items()).any(|kind| {
                        matches!(kind, FieldKind::Struct { message: Some(name) } if *name == msg.name)
                    })
                });
                let how = match (carried, embedded) {
                    (true, true) => "carried inside an envelope and embedded as a wire-23 struct",
                    (false, true) => "embedded as a wire-23 struct",
                    _ => "carried inside an envelope",
                };
                format!(
                    "`{}` (inner type 0x{id:08X}), {}, {how}.",
                    msg.name,
                    direction_text(t.direction)
                )
            }
            _ => format!("`{}`: nested field sequence.", msg.name),
        };
        if !msg.notes.is_empty() {
            doc.push_str("\n\n");
            doc.push_str(&doc_text(&msg.notes));
        }
        for field in &msg.unnumbered_fields {
            doc.push_str(&format!(
                "\n\nPrior art also names `{}` without a field number: {}",
                field.name,
                doc_text(&field.notes)
            ));
        }
        if msg.unknown_fields_sensitive != Sensitivity::None {
            doc.push_str(&format!(
                "\n\nFields this schema does not name are treated as {}.",
                msg.unknown_fields_sensitive
            ));
        }
        doc
    }

    fn message(&self, msg: &MessageDef) -> Result<TokenStream, GenError> {
        let g = g();
        let name = Self::type_ident(&msg.name);
        let name_str = name.to_string();
        let msg_name = &msg.name;
        let doc = self.message_doc(msg);
        let fields: Vec<FieldGen> = msg
            .fields
            .iter()
            .map(|fd| self.field(msg, fd))
            .collect::<Result<_, _>>()?;

        let struct_fields = fields.iter().map(|f| {
            let ident = &f.ident;
            let base = &f.base_ty;
            let doc = &f.doc;
            let ty = if f.repeated {
                quote!(::std::vec::Vec<#base>)
            } else if f.optional {
                quote!(::core::option::Option<#base>)
            } else {
                quote!(#base)
            };
            let doc = doc_attrs(doc);
            quote! {
                #doc
                pub #ident: #ty,
            }
        });

        // The numbers this type names, ascending (trove-schema checks the order), with whether each repeats:
        // `FieldSource::into_unknown` keeps the other fields, and repeats of non-repeated ones.
        let known = fields.iter().map(|f| {
            let num = proc_macro2::Literal::u32_unsuffixed(f.num);
            let repeated = f.repeated;
            quote!((#num, #repeated))
        });
        let known = quote!(&[#(#known),*]);

        // Locals the generated code introduces itself start with `__`; schema field names start with a
        // lowercase letter (trove-schema checks it), so a field called `field` or `fields` cannot shadow them.
        let from_source = if fields.is_empty() {
            quote! {
                ::core::result::Result::Ok(Self { unknown_fields: __source.into_unknown(#known) })
            }
        } else {
            let slots = fields.iter().map(|f| {
                let ident = &f.ident;
                if f.repeated {
                    quote!(let mut #ident = ::std::vec::Vec::new();)
                } else {
                    quote!(let mut #ident = ::core::option::Option::None;)
                }
            });
            let arms = fields.iter().map(|f| {
                let ident = &f.ident;
                let num = proc_macro2::Literal::u32_unsuffixed(f.num);
                let decode = &f.decode;
                if f.repeated {
                    quote!(#num => #ident.push(#decode),)
                } else {
                    quote!(#num if #ident.is_none() => #ident = ::core::option::Option::Some(#decode),)
                }
            });
            let finish = fields.iter().map(|f| {
                let ident = &f.ident;
                let name = &f.name;
                if f.repeated || f.optional {
                    quote!(#ident,)
                } else if let Some(fill) = &f.fill {
                    quote!(#ident: #ident #fill,)
                } else {
                    quote!(#ident: #g::required(M, #name, #ident)?,)
                }
            });
            let name_const = if fields.iter().any(|f| f.uses_name) {
                quote!(const M: &str = #msg_name;)
            } else {
                quote!()
            };
            quote! {
                #name_const
                #(#slots)*
                let __fields = __source.fields();
                for __field in __fields {
                    match __field.num {
                        #(#arms)*
                        _ => {}
                    }
                }
                ::core::result::Result::Ok(Self {
                    #(#finish)*
                    unknown_fields: __source.into_unknown(#known),
                })
            }
        };

        let to_fields = if fields.is_empty() {
            quote!(self.unknown_fields.clone())
        } else {
            let count = proc_macro2::Literal::usize_unsuffixed(fields.len());
            let pushes = fields.iter().map(|f| {
                let ident = &f.ident;
                if f.repeated {
                    let encode = (f.encode)(quote!(__value));
                    quote! {
                        for __value in &self.#ident {
                            __out.push(#encode);
                        }
                    }
                } else if f.optional {
                    let encode = (f.encode)(quote!(__value));
                    quote! {
                        if let ::core::option::Option::Some(__value) = &self.#ident {
                            __out.push(#encode);
                        }
                    }
                } else {
                    let encode = (f.encode)(quote!(__value));
                    quote! {
                        let __value = &self.#ident;
                        __out.push(#encode);
                    }
                }
            });
            quote! {
                let mut __out = ::std::vec::Vec::with_capacity(#count + self.unknown_fields.len());
                #(#pushes)*
                __out.extend(self.unknown_fields.iter().cloned());
                __out
            }
        };

        let debug_fields = fields.iter().map(|f| {
            let ident = &f.ident;
            let name = &f.name;
            match f.sensitive {
                Sensitivity::None => quote!(.field(#name, &self.#ident)),
                class => {
                    let class = match class {
                        Sensitivity::AccountId => quote!(#g::Sensitivity::AccountId),
                        Sensitivity::Personal => quote!(#g::Sensitivity::Personal),
                        _ => quote!(#g::Sensitivity::Secret),
                    };
                    if f.hidden && f.repeated {
                        quote!(.field(#name, &#g::HiddenEach(self.#ident.len(), #class)))
                    } else if f.hidden && f.optional {
                        quote!(.field(#name, &self.#ident.as_ref().map(|_| #g::Hidden(#class))))
                    } else if f.hidden {
                        quote!(.field(#name, &#g::Hidden(#class)))
                    } else {
                        quote!(.field(#name, &#g::Masked(&self.#ident, #class)))
                    }
                }
            }
        });

        let manual_default = fields.iter().any(|f| f.needs_manual_default);
        let derives = if manual_default {
            quote!(#[derive(Clone, PartialEq, Eq)])
        } else {
            quote!(#[derive(Clone, PartialEq, Eq, Default)])
        };
        let default_impl = if manual_default {
            let defaults = fields.iter().map(|f| {
                let ident = &f.ident;
                let value = if f.repeated {
                    quote!(::std::vec::Vec::new())
                } else if f.optional {
                    quote!(::core::option::Option::None)
                } else {
                    f.default.clone()
                };
                quote!(#ident: #value,)
            });
            // The leading space makes prettyplease print `/// The`, as a `///` comment in `quote!` does.
            let doc = if fields.iter().any(|f| f.fill.is_some()) {
                " The schema's constants and defaults where it has them, empty values elsewhere."
            } else {
                " Constants from prior art where the schema has them, empty values elsewhere."
            };
            quote! {
                #[doc = #doc]
                impl ::core::default::Default for #name {
                    fn default() -> Self {
                        Self {
                            #(#defaults)*
                            unknown_fields: ::std::vec::Vec::new(),
                        }
                    }
                }
            }
        } else {
            quote!()
        };

        let message_impl = match msg.role {
            MessageRole::TopLevel(id) | MessageRole::Inner(id) => {
                let id = hex_id(id);
                quote! {
                    impl #g::Message for #name {
                        const NAME: &'static str = #msg_name;
                        const TYPE_ID: u32 = #id;
                    }
                }
            }
            MessageRole::Struct => quote!(),
        };

        let doc = doc_attrs(&doc);
        Ok(quote! {
            #doc
            #derives
            pub struct #name {
                #(#struct_fields)*
                /// Fields this schema does not name, and repeats of non-repeated fields, in wire order.
                pub unknown_fields: ::std::vec::Vec<#g::RawField>,
            }

            impl #g::FieldSet for #name {
                fn from_source(
                    __source: #g::FieldSource<'_>,
                    __budget: &mut #g::FieldBudget,
                ) -> ::core::result::Result<Self, #g::TypedError> {
                    #from_source
                }

                fn to_fields(&self) -> ::std::vec::Vec<#g::RawField> {
                    #to_fields
                }
            }

            #message_impl

            #default_impl

            impl ::core::fmt::Debug for #name {
                fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                    f.debug_struct(#name_str)
                        #(#debug_fields)*
                        .field("unknown_fields", &self.unknown_fields)
                        .finish()
                }
            }
        })
    }

    fn envelope(&self, msg: &MessageDef) -> Result<TokenStream, GenError> {
        let g = g();
        let Some(env) = &msg.envelope else {
            return Ok(quote!());
        };
        let name = Self::type_ident(&msg.name);
        let enum_name = format_ident!("{}Inner", type_name(&msg.name));
        let msg_name = &msg.name;
        let payload_def = msg
            .field(env.payload_field)
            .ok_or_else(|| self.err(format!("{}: envelope payload field missing", msg.name)))?;
        let type_def = msg
            .field(env.type_field)
            .ok_or_else(|| self.err(format!("{}: envelope type field missing", msg.name)))?;
        let payload = self.field_ident(msg, &payload_def.name)?;
        let payload_name = &payload_def.name;
        let type_field = self.field_ident(msg, &type_def.name)?;

        let mut inner: Vec<(&TypeDef, Ident)> = env
            .inner
            .iter()
            .filter_map(|n| self.set.type_by_name(n))
            .map(|t| (t, Self::type_ident(&t.name)))
            .collect();
        inner.sort_by(|a, b| a.0.name.cmp(&b.0.name));

        let variants = inner.iter().map(|(t, ident)| {
            let doc = format!("`{}` (0x{:08X}).", t.name, t.id);
            quote! {
                #[doc = #doc]
                #ident(#ident),
            }
        });
        let type_ids = inner
            .iter()
            .map(|(_, ident)| quote!(Self::#ident(_) => <#ident as #g::Message>::TYPE_ID,));
        let to_raws = inner
            .iter()
            .map(|(_, ident)| quote!(Self::#ident(message) => #g::Message::to_raw(message),));
        let froms = inner.iter().map(|(_, ident)| {
            quote! {
                impl ::core::convert::From<#ident> for #enum_name {
                    fn from(message: #ident) -> Self {
                        Self::#ident(message)
                    }
                }
            }
        });
        let arms = inner.iter().map(|(t, ident)| {
            let id = hex_id(t.id);
            quote!(#id => #enum_name::#ident(#g::inner::<#ident>(raw, &mut __budget)?),)
        });

        let type_expr = if type_def.optional {
            quote!(self.#type_field.unwrap_or(0))
        } else {
            quote!(self.#type_field)
        };
        // The payload is laid out as the inner type, so its Floats and Results are read by the set's hints.
        let fields_expr = if payload_def.optional {
            quote! {
                match &self.#payload {
                    ::core::option::Option::Some(payload) => {
                        __budget.parse_nested_hinted(&payload.0, type_id, &HINTS)
                    }
                    ::core::option::Option::None => ::core::result::Result::Ok(::std::vec::Vec::new()),
                }
            }
        } else {
            quote!(__budget.parse_nested_hinted(&self.#payload.0, type_id, &HINTS))
        };
        // The envelope's own field slots, which count against the inner message's budget: one per typed
        // field, and the slots of the unknown fields (structs and lists hold more than one).
        let own_terms = msg
            .fields
            .iter()
            .map(|fd| {
                let ident = self.field_ident(msg, &fd.name)?;
                Ok(if fd.repeated {
                    quote!(self.#ident.len())
                } else if fd.optional {
                    quote!(usize::from(self.#ident.is_some()))
                } else {
                    quote!(1)
                })
            })
            .collect::<Result<Vec<_>, GenError>>()?;
        let own_count = quote!(#(#own_terms +)* #g::slots(&self.unknown_fields));
        let own_id = match msg.role {
            MessageRole::TopLevel(id) | MessageRole::Inner(id) => {
                let id = hex_id(id);
                quote!(#id)
            }
            MessageRole::Struct => quote!(0),
        };
        let payload_value = if payload_def.optional {
            quote!(::core::option::Option::Some(#g::EnvelopePayload::from_fields(&raw.fields)))
        } else {
            quote!(#g::EnvelopePayload::from_fields(&raw.fields))
        };
        let type_value = if type_def.optional {
            quote!(::core::option::Option::Some(raw.type_id))
        } else {
            quote!(raw.type_id)
        };
        let enum_doc = format!("Inner messages `{}` can carry.", msg.name);

        Ok(quote! {
            #[doc = #enum_doc]
            #[allow(clippy::large_enum_variant)]
            #[derive(Debug, Clone, PartialEq, Eq)]
            pub enum #enum_name {
                #(#variants)*
                /// An inner type this schema set does not list for the envelope (its id and parsed fields).
                Unknown(#g::RawMessage),
            }

            impl #enum_name {
                /// Type id of the inner message.
                pub fn type_id(&self) -> u32 {
                    match self {
                        #(#type_ids)*
                        Self::Unknown(raw) => raw.type_id,
                    }
                }

                /// The inner message as a raw message (inner type id and fields).
                pub fn to_raw(&self) -> #g::RawMessage {
                    match self {
                        #(#to_raws)*
                        Self::Unknown(raw) => raw.clone(),
                    }
                }
            }

            #(#froms)*

            impl #name {
                /// Decodes the payload as the inner type the type field names, without limits.
                pub fn inner(&self) -> ::core::result::Result<#enum_name, #g::TypedError> {
                    self.inner_with(#g::ParseLimits::UNLIMITED)
                }

                /// Decodes the payload as the inner type the type field names, within `limits`. The payload is
                /// a nested sequence one level below this message's body; its fields count against
                /// `max_fields` together with this message's own. It is parsed with this set's [`HINTS`],
                /// so the inner type's Floats and Results read as such. The parsed fields are handed to the
                /// inner message, so its unknown fields are not copied.
                pub fn inner_with(
                    &self,
                    limits: #g::ParseLimits,
                ) -> ::core::result::Result<#enum_name, #g::TypedError> {
                    let type_id: u32 = #type_expr;
                    let mut __budget = #g::envelope_budget(#own_id, #own_count, limits)?;
                    let fields = #fields_expr.map_err(|error| #g::TypedError::Nested {
                        message: #msg_name,
                        field: #payload_name,
                        error,
                    })?;
                    let raw = #g::RawMessage { type_id, fields };
                    ::core::result::Result::Ok(match type_id {
                        #(#arms)*
                        _ => #enum_name::Unknown(raw),
                    })
                }

                /// Builds the envelope around an inner message; other fields take their defaults.
                pub fn wrap(inner: impl ::core::convert::Into<#enum_name>) -> Self {
                    let raw = inner.into().to_raw();
                    Self {
                        #payload: #payload_value,
                        #type_field: #type_value,
                        ..::core::default::Default::default()
                    }
                }
            }
        })
    }

    fn any_message(&self) -> TokenStream {
        let g = g();
        let set_name = self.set.name();
        let types: Vec<(&TypeDef, Ident)> = self
            .set
            .types()
            .map(|t| (t, Self::type_ident(&t.name)))
            .collect();
        let variants = types.iter().map(|(t, ident)| {
            let doc = format!("`{}` (0x{:08X}).", t.name, t.id);
            quote! {
                #[doc = #doc]
                #ident(#ident),
            }
        });
        let type_ids = types
            .iter()
            .map(|(_, ident)| quote!(Self::#ident(_) => <#ident as #g::Message>::TYPE_ID,));
        let names = types
            .iter()
            .map(|(_, ident)| quote!(Self::#ident(_) => ::core::option::Option::Some(<#ident as #g::Message>::NAME),));
        let to_raws = types
            .iter()
            .map(|(_, ident)| quote!(Self::#ident(message) => #g::Message::to_raw(message),));
        let froms = types.iter().map(|(_, ident)| {
            quote! {
                impl ::core::convert::From<#ident> for AnyMessage {
                    fn from(message: #ident) -> Self {
                        Self::#ident(message)
                    }
                }
            }
        });
        let decode_arms = types.iter().map(|(t, ident)| {
            let id = hex_id(t.id);
            quote!(#id => AnyMessage::#ident(<#ident as #g::Message>::from_raw_with(raw, limits)?),)
        });
        let owned_arms = types.iter().map(|(t, ident)| {
            let id = hex_id(t.id);
            quote!(#id => AnyMessage::#ident(<#ident as #g::Message>::from_raw_owned(raw, limits)?),)
        });
        let name_arms = types.iter().map(|(t, _)| {
            let id = hex_id(t.id);
            let name = &t.name;
            quote!(#id => ::core::option::Option::Some(#name),)
        });
        quote! {
            /// Name of the schema set this module was generated from.
            pub const SCHEMA_SET: &str = #set_name;

            /// Every top-level message of this schema set.
            // Variant sizes follow the schema; boxing them would cost an allocation per message.
            #[allow(clippy::large_enum_variant)]
            #[derive(Debug, Clone, PartialEq, Eq)]
            pub enum AnyMessage {
                #(#variants)*
                /// A type id this schema set does not name.
                Unknown(#g::RawMessage),
            }

            impl AnyMessage {
                /// Type id.
                pub fn type_id(&self) -> u32 {
                    match self {
                        #(#type_ids)*
                        Self::Unknown(raw) => raw.type_id,
                    }
                }

                /// Schema name, `None` for [`AnyMessage::Unknown`].
                pub fn name(&self) -> ::core::option::Option<&'static str> {
                    match self {
                        #(#names)*
                        Self::Unknown(_) => ::core::option::Option::None,
                    }
                }

                /// The message as a raw message, encoded canonically.
                pub fn to_raw(&self) -> #g::RawMessage {
                    match self {
                        #(#to_raws)*
                        Self::Unknown(raw) => raw.clone(),
                    }
                }
            }

            #(#froms)*

            /// Decodes a raw message into its typed form, without limits; a type id this set does not name
            /// gives [`AnyMessage::Unknown`].
            pub fn decode_any(raw: &#g::RawMessage) -> ::core::result::Result<AnyMessage, #g::TypedError> {
                decode_any_with(raw, #g::ParseLimits::UNLIMITED)
            }

            /// [`decode_any`] within `limits`, as `Message::from_raw_with`. Unknown fields, and the fields of
            /// a type this set does not name, are copied.
            pub fn decode_any_with(
                raw: &#g::RawMessage,
                limits: #g::ParseLimits,
            ) -> ::core::result::Result<AnyMessage, #g::TypedError> {
                ::core::result::Result::Ok(match raw.type_id {
                    #(#decode_arms)*
                    _ => AnyMessage::Unknown(#g::copy_unknown_message(raw, limits)?),
                })
            }

            /// [`decode_any_with`] taking the message, as `Message::from_raw_owned`: no field is copied.
            pub fn decode_any_owned(
                raw: #g::RawMessage,
                limits: #g::ParseLimits,
            ) -> ::core::result::Result<AnyMessage, #g::TypedError> {
                ::core::result::Result::Ok(match raw.type_id {
                    #(#owned_arms)*
                    _ => AnyMessage::Unknown(#g::unknown_message(raw, limits)?),
                })
            }

            /// Schema name of a top-level type id.
            pub fn type_name(type_id: u32) -> ::core::option::Option<&'static str> {
                match type_id {
                    #(#name_arms)*
                    _ => ::core::option::Option::None,
                }
            }
        }
    }

    fn enums(&self) -> TokenStream {
        let enums: Vec<&EnumDef> = self.set.enums().collect();
        if enums.is_empty() {
            return quote!();
        }
        let modules = enums.iter().map(|e| {
            let module = format_ident!("{}", e.name);
            let repr = format_ident!("{}", e.repr.as_str());
            let mut doc = format!("Values of enum `{}`.", e.name);
            if !e.notes.is_empty() {
                doc.push_str("\n\n");
                doc.push_str(&doc_text(&e.notes));
            }
            let consts = e.values.iter().map(|v| {
                let ident = format_ident!("{}", v.name.to_shouty_snake_case());
                let value = int_lit(v.value);
                let doc = if v.notes.is_empty() {
                    format!("`{}`.", v.name)
                } else {
                    format!("`{}`: {}", v.name, doc_text(&v.notes))
                };
                quote! {
                    #[doc = #doc]
                    pub const #ident: #repr = #value;
                }
            });
            let arms = e.values.iter().map(|v| {
                let value = int_lit(v.value);
                let name = &v.name;
                quote!(#value => ::core::option::Option::Some(#name),)
            });
            let doc = doc_attrs(&doc);
            quote! {
                #doc
                pub mod #module {
                    #(#consts)*

                    /// Name of a value.
                    pub fn name(value: #repr) -> ::core::option::Option<&'static str> {
                        match value {
                            #(#arms)*
                            _ => ::core::option::Option::None,
                        }
                    }
                }
            }
        });
        quote! {
            /// Named values of the schema set's enums.
            pub mod enums {
                #(#modules)*
            }
        }
    }

    /// `Hints` and `HINTS`: the Float and Result fields of every type with an id (trove-schema makes
    /// the types that share an id agree on them), lists of them included.
    fn hints(&self) -> TokenStream {
        let g = g();
        // (type id, whether Results) -> the field numbers.
        let mut table: BTreeMap<(u32, bool), BTreeSet<u32>> = BTreeMap::new();
        for msg in self.set.messages() {
            let Some(id) = msg.type_id() else {
                continue;
            };
            for fd in &msg.fields {
                let results = match fd.kind.hinted() {
                    Some(FieldKind::F32) => false,
                    Some(FieldKind::Result) => true,
                    _ => continue,
                };
                table.entry((id, results)).or_default().insert(fd.num);
            }
        }
        let arms = table.iter().map(|((id, results), nums)| {
            let id = hex_id(*id);
            let nums = field_pattern(nums);
            let hint = if *results {
                quote!(#g::Hint::Result)
            } else {
                quote!(#g::Hint::Float)
            };
            quote!((#id, #nums) => ::core::option::Option::Some(#hint),)
        });
        let kind = if table.is_empty() {
            quote! {
                fn kind(&self, _type_id: u32, _field: u32) -> ::core::option::Option<#g::Hint> {
                    ::core::option::Option::None
                }
            }
        } else {
            quote! {
                fn kind(&self, type_id: u32, field: u32) -> ::core::option::Option<#g::Hint> {
                    match (type_id, field) {
                        #(#arms)*
                        _ => ::core::option::Option::None,
                    }
                }
            }
        };
        quote! {
            /// Which fields of this set's types are Floats and which are Results: every `f32` and `result`
            /// field of every type with an id, and every list of them (a list's items take its field's
            /// hint). `trove_codec`'s hinted parsers read a Float's wire 5 as four bytes, and a Result's
            /// wire 6 as a code and a text, only where these say so.
            #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
            pub struct Hints;

            impl #g::WireHints for Hints {
                #kind
            }

            /// This set's [`Hints`], for `trove_codec`'s `_hinted` parsers.
            pub static HINTS: Hints = Hints;
        }
    }

    /// The `net_events` module: a constant per event name, `component`, and `SIGNATURES` sorted by name.
    fn net_events(&self) -> Result<TokenStream, GenError> {
        let g = g();
        let events: Vec<&NetEventDef> = self.set.net_events().collect();
        let mut constants = Vec::with_capacity(events.len());
        let mut seen: BTreeMap<String, &str> = BTreeMap::new();
        for event in &events {
            let constant = net_event_const(&event.name).ok_or_else(|| {
                self.err(format!(
                    "net event `{}` gives no Rust constant name",
                    event.name
                ))
            })?;
            if let Some(other) = seen.insert(constant.clone(), &event.name) {
                return Err(self.err(format!(
                    "net events `{other}` and `{}` both give the constant {constant}",
                    event.name
                )));
            }
            let constant = format_ident!("{constant}");
            let name = &event.name;
            let doc = format!("`{name}`.");
            constants.push(quote! {
                #[doc = #doc]
                pub const #constant: &str = #name;
            });
        }
        let uses_kinds = events
            .iter()
            .flat_map(|e| e.params_handled.iter().chain(&e.params_sent))
            .any(|list| !list.is_empty());
        let lists = |lists: &[Vec<ParamKind>]| {
            let lists = lists.iter().map(|list| {
                let kinds = list.iter().map(|kind| {
                    let kind = param_kind_ident(*kind);
                    quote!(ParamKind::#kind)
                });
                quote!(&[#(#kinds),*])
            });
            quote!(&[#(#lists),*])
        };
        let entries = events.iter().map(|event| {
            let name = &event.name;
            let component = match event.component {
                Some(c) => {
                    let c = proc_macro2::Literal::u32_unsuffixed(c);
                    quote!(::core::option::Option::Some(#c))
                }
                None => quote!(::core::option::Option::None),
            };
            let handled = lists(&event.params_handled);
            let sent = lists(&event.params_sent);
            quote! {
                #g::NetEventSignature {
                    name: #name,
                    component: #component,
                    handled: #handled,
                    sent: #sent,
                },
            }
        });
        let import = if uses_kinds {
            quote!(use #g::ParamKind;)
        } else {
            quote!()
        };
        Ok(quote! {
            /// The net events of this schema set (`netevents.yaml`): `WORLD_NET_EVENT` carries an event by
            /// name, its parameters in a `NetEventParams` blob.
            pub mod net_events {
                #import

                /// The event names, the strings the client compares.
                pub mod names {
                    #(#constants)*
                }

                /// The component that handles event `name`, field 4 of `WORLD_NET_EVENT` (INFERRED: the
                /// component's registry index), where the set knows it.
                pub fn component(name: &str) -> ::core::option::Option<u32> {
                    #g::net_event(SIGNATURES, name).and_then(|event| event.component)
                }

                /// Every event of the set, sorted by name, with the parameter lists the client's handlers
                /// read and its senders write.
                pub static SIGNATURES: &[#g::NetEventSignature] = &[
                    #(#entries)*
                ];
            }
        })
    }
}

fn describe_kind(kind: &FieldKind) -> String {
    match kind {
        FieldKind::Int { ty, enum_name } => match enum_name {
            Some(e) => format!("{ty} (enum `{e}`)"),
            None => ty.to_string(),
        },
        FieldKind::Bool => "bool".to_owned(),
        FieldKind::String => "string".to_owned(),
        FieldKind::Bytes => "bytes".to_owned(),
        FieldKind::Message { name } => format!("nested `{name}`"),
        FieldKind::Blob { codec } => format!("blob `{codec}`"),
        FieldKind::EnvelopePayload => "envelope payload".to_owned(),
        FieldKind::F32 => "f32 (wire 5, four bytes)".to_owned(),
        FieldKind::F64 => "f64 (wire 5)".to_owned(),
        FieldKind::Byte => "byte (wire 4)".to_owned(),
        FieldKind::Result => "result (wire 6, a code and a text)".to_owned(),
        FieldKind::Struct {
            message: Some(name),
        } => format!("embedded `{name}` (wire 23)"),
        FieldKind::Struct { message: None } => {
            "embedded struct (wire 23) of a type the schema does not name".to_owned()
        }
        FieldKind::List { items } => format!("list (wire 31) of {}", describe_kind(items)),
        FieldKind::Any => "any wire (layout unknown)".to_owned(),
    }
}

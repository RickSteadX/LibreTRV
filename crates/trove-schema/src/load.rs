//! Loading and validating schema sets and profiles from YAML.
//!
//! Loading never stops at the first problem: every file is read and checked, and all problems come back
//! together in [`LoadError::Invalid`], each naming its file and key path.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::de::DeserializeOwned;

use crate::error::{Issues, LoadError};
use crate::model::{
    BlobDef, BlobMark, ConstValue, DefaultValue, EnumDef, EnumValue, EnvelopeDef, Example,
    ExeProvenance, ExeRegistry, FieldDef, FieldKind, ForceWire, Framing, IntType, KeyLocation,
    MessageDef, MessageRole, NetEventDef, ParamKind, Profile, Provenance, SchemaSet, Sensitivity,
    SetMeta, TypeDef, TypeScope, UnnumberedField, VersionCheck,
};
use crate::yaml::{
    BlobDoc, EnumDoc, EnumValueDoc, ExeProvenanceDoc, FieldDoc, ItemsDoc, KeyLocationDoc, KindDoc,
    MessageDoc, NetEventDoc, OrderedMap, ProfileDoc, SetDoc, TypeDoc, UnnumberedDoc,
};

/// Field name the generated code uses for unknown fields; schemas may not use it.
const RESERVED_FIELD_NAMES: &[&str] = &["unknown_fields"];

fn read_text(path: &Path) -> Result<String, LoadError> {
    fs::read_to_string(path).map_err(|source| LoadError::Io {
        path: path.to_path_buf(),
        source,
    })
}

/// Parses `path` as `T`, recording a parse failure as an issue (and returning `None`).
fn read_yaml<T: DeserializeOwned>(
    path: &Path,
    issues: &mut Issues,
) -> Result<Option<T>, LoadError> {
    let text = read_text(path)?;
    let has_content = text.lines().any(|line| {
        let line = line.trim();
        !line.is_empty() && !line.starts_with('#') && line != "---"
    });
    let parsed = if has_content {
        serde_norway::from_str::<T>(&text)
    } else {
        serde_norway::from_str::<T>("{}")
    };
    match parsed {
        Ok(value) => Ok(Some(value)),
        Err(err) => {
            issues.push(path, "", err.to_string());
            Ok(None)
        }
    }
}

/// `*.yaml` files directly inside `dir`, sorted by name. A missing directory gives an empty list.
fn yaml_files(dir: &Path) -> Result<Vec<PathBuf>, LoadError> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => {
            return Err(LoadError::Io {
                path: dir.to_path_buf(),
                source,
            });
        }
    };
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|source| LoadError::Io {
            path: dir.to_path_buf(),
            source,
        })?;
        let path = entry.path();
        if path.is_file() && path.extension().is_some_and(|ext| ext == "yaml") {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

pub(crate) fn is_screaming_snake(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_uppercase())
        && name
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        && !name.ends_with('_')
        && !name.contains("__")
}

pub(crate) fn is_snake(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && !name.ends_with('_')
        && !name.contains("__")
}

fn is_upper_camel(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_uppercase())
        && name.chars().all(|c| c.is_ascii_alphanumeric())
}

/// Whether `text` is non-empty and only hex digits (`from_str_radix` alone also takes a leading `+`).
fn all_hex(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Parses `0x` followed by exactly eight hex digits (the canonical spelling of a type id).
pub(crate) fn parse_type_id(text: &str) -> Option<u32> {
    let digits = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))?;
    if digits.len() != 8 || !all_hex(digits) {
        return None;
    }
    u32::from_str_radix(digits, 16).ok()
}

/// Parses `0x` followed by 1 to 16 hex digits.
fn parse_hex_u64(text: &str) -> Option<u64> {
    let digits = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))?;
    if digits.len() > 16 || !all_hex(digits) {
        return None;
    }
    u64::from_str_radix(digits, 16).ok()
}

/// Lower-cases a SHA-256 hex digest after checking its shape.
pub(crate) fn normalize_sha256(text: &str) -> Option<String> {
    (text.len() == 64 && text.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| text.to_ascii_lowercase())
}

/// A path relative to an install directory that cannot escape it.
fn is_safe_relative(path: &str) -> bool {
    let path = Path::new(path);
    !path.as_os_str().is_empty()
        && path.components().all(|c| matches!(c, Component::Normal(_)))
        && !path.to_string_lossy().contains('\\')
}

fn decode_hex(text: &str) -> Option<Vec<u8>> {
    let digits: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if !digits.len().is_multiple_of(2) || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..digits.len())
        .step_by(2)
        .map(|i| {
            digits
                .get(i..i + 2)
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
        })
        .collect()
}

/// Kind attributes shared by numbered and unnumbered fields and list items.
struct KindAttrs<'a> {
    kind: KindDoc,
    int: Option<IntType>,
    message: Option<&'a str>,
    codec: Option<&'a str>,
    enum_name: Option<&'a str>,
    items: Option<&'a ItemsDoc>,
}

impl<'a> KindAttrs<'a> {
    fn of_items(doc: &'a ItemsDoc) -> Self {
        Self {
            kind: doc.kind,
            int: doc.int,
            message: doc.message.as_deref(),
            codec: doc.codec.as_deref(),
            enum_name: doc.enum_name.as_deref(),
            items: doc.items.as_deref(),
        }
    }
}

fn build_kind(
    attrs: &KindAttrs<'_>,
    file: &Path,
    key: &str,
    issues: &mut Issues,
) -> Option<FieldKind> {
    let mut extra = Vec::new();
    let mut need = |present: bool, attr: &'static str, wanted: bool| {
        if present && !wanted {
            extra.push(attr);
        }
    };
    let is = |k: KindDoc| attrs.kind == k;
    need(attrs.int.is_some(), "int", is(KindDoc::Int));
    need(
        attrs.message.is_some(),
        "message",
        is(KindDoc::Message) || is(KindDoc::Struct),
    );
    need(attrs.codec.is_some(), "codec", is(KindDoc::Blob));
    need(attrs.enum_name.is_some(), "enum", is(KindDoc::Int));
    need(attrs.items.is_some(), "items", is(KindDoc::List));
    if !extra.is_empty() {
        issues.push(
            file,
            key,
            format!(
                "attribute(s) {} do not apply to kind {:?}",
                extra.join(", "),
                attrs.kind
            ),
        );
        return None;
    }
    let kind = match attrs.kind {
        KindDoc::Int => match attrs.int {
            Some(ty) => FieldKind::Int {
                ty,
                enum_name: attrs.enum_name.map(str::to_owned),
            },
            None => {
                issues.push(
                    file,
                    key,
                    "kind int needs `int: <u8|u16|u32|u64|i8|i16|i32|i64>`",
                );
                return None;
            }
        },
        KindDoc::Bool => FieldKind::Bool,
        KindDoc::String => FieldKind::String,
        KindDoc::Bytes => FieldKind::Bytes,
        KindDoc::Message => match attrs.message {
            Some(name) => FieldKind::Message {
                name: name.to_owned(),
            },
            None => {
                issues.push(file, key, "kind message needs `message: <MESSAGE_NAME>`");
                return None;
            }
        },
        KindDoc::Blob => match attrs.codec {
            Some(codec) => FieldKind::Blob {
                codec: codec.to_owned(),
            },
            None => {
                issues.push(file, key, "kind blob needs `codec: <BlobName>`");
                return None;
            }
        },
        KindDoc::EnvelopePayload => FieldKind::EnvelopePayload,
        KindDoc::F32 => FieldKind::F32,
        KindDoc::F64 => FieldKind::F64,
        KindDoc::Byte => FieldKind::Byte,
        KindDoc::Result => FieldKind::Result,
        KindDoc::Struct => FieldKind::Struct {
            message: attrs.message.map(str::to_owned),
        },
        KindDoc::List => {
            let Some(items) = attrs.items else {
                issues.push(file, key, "kind list needs `items: {kind: <KIND>, ...}`");
                return None;
            };
            let key = format!("{key}.items");
            let items = build_kind(&KindAttrs::of_items(items), file, &key, issues)?;
            if items == FieldKind::EnvelopePayload {
                issues.push(file, &key, "a list item cannot be an envelope payload");
                return None;
            }
            FieldKind::List {
                items: Box::new(items),
            }
        }
        KindDoc::Any => FieldKind::Any,
    };
    Some(kind)
}

fn build_const(
    value: &serde_norway::Value,
    kind: &FieldKind,
    file: &Path,
    key: &str,
    issues: &mut Issues,
) -> Option<ConstValue> {
    use serde_norway::Value;
    match (kind, value) {
        (FieldKind::Int { ty, .. }, Value::Number(n)) => {
            let v = n
                .as_i64()
                .map(i128::from)
                .or_else(|| n.as_u64().map(i128::from));
            match v {
                Some(v) if ty.contains(v) => Some(ConstValue::Int(v)),
                _ => {
                    issues.push(file, key, format!("const {n} does not fit {ty}"));
                    None
                }
            }
        }
        (FieldKind::Bool, Value::Bool(b)) => Some(ConstValue::Bool(*b)),
        (FieldKind::String, Value::String(s)) => Some(ConstValue::Str(s.clone())),
        (FieldKind::Bytes, Value::String(s)) => match decode_hex(s) {
            Some(bytes) => Some(ConstValue::Bytes(bytes)),
            None => {
                issues.push(
                    file,
                    key,
                    "a bytes const is hex text: pairs of hex digits, spaces allowed",
                );
                None
            }
        },
        (FieldKind::Int { .. } | FieldKind::Bool | FieldKind::String | FieldKind::Bytes, _) => {
            issues.push(
                file,
                key,
                format!(
                    "const has the wrong YAML type for kind {} (quote string constants)",
                    kind.name()
                ),
            );
            None
        }
        _ => {
            issues.push(
                file,
                key,
                "const is only supported on int, bool, string and bytes fields",
            );
            None
        }
    }
}

/// The `default:` of a field of kind `kind`: an integer that fits the field, a boolean, a string, hex text
/// for bytes, a number for a float (rounded to the nearest float) or a double, an integer from 0 to 255
/// for a byte.
fn build_default(
    value: &serde_norway::Value,
    kind: &FieldKind,
    file: &Path,
    key: &str,
    issues: &mut Issues,
) -> Option<DefaultValue> {
    use serde_norway::{Number, Value};
    let integer = |n: &Number| {
        n.as_i64()
            .map(i128::from)
            .or_else(|| n.as_u64().map(i128::from))
    };
    let mut refuse = |message: String| {
        issues.push(file, key, message);
        None
    };
    match (kind, value) {
        (FieldKind::Int { ty, .. }, Value::Number(n)) => match integer(n) {
            Some(v) if ty.contains(v) => Some(DefaultValue::Int(v)),
            _ => refuse(format!("default {n} does not fit {ty}")),
        },
        (FieldKind::Byte, Value::Number(n)) => {
            match integer(n).and_then(|v| u8::try_from(v).ok()) {
                Some(v) => Some(DefaultValue::Byte(v)),
                None => refuse(format!("default {n} does not fit a byte (0 to 255)")),
            }
        }
        (FieldKind::F32, Value::Number(n)) => match n.as_f64() {
            // Rounded to the nearest float, as a float literal in the client's source would be.
            Some(v) if v.is_finite() && !(v as f32).is_finite() => {
                refuse(format!("default {n} does not fit an f32"))
            }
            Some(v) => Some(DefaultValue::F32((v as f32).to_bits())),
            None => refuse(format!("default {n} is not a number")),
        },
        (FieldKind::F64, Value::Number(n)) => match n.as_f64() {
            Some(v) => Some(DefaultValue::F64(v.to_bits())),
            None => refuse(format!("default {n} is not a number")),
        },
        (FieldKind::Bool, Value::Bool(b)) => Some(DefaultValue::Bool(*b)),
        (FieldKind::String, Value::String(s)) => Some(DefaultValue::Str(s.clone())),
        (FieldKind::Bytes, Value::String(s)) => match decode_hex(s) {
            Some(bytes) => Some(DefaultValue::Bytes(bytes)),
            None => refuse(
                "a bytes default is hex text: pairs of hex digits, spaces allowed".to_owned(),
            ),
        },
        (
            FieldKind::Int { .. }
            | FieldKind::Bool
            | FieldKind::String
            | FieldKind::Bytes
            | FieldKind::F32
            | FieldKind::F64
            | FieldKind::Byte,
            _,
        ) => refuse(format!(
            "default has the wrong YAML type for kind {} (quote string defaults)",
            kind.name()
        )),
        _ => refuse(
            "default is only supported on int, bool, string, bytes, f32, f64 and byte fields"
                .to_owned(),
        ),
    }
}

/// Whether `kind` can carry `sensitive`. On a struct or a list the mark applies to every value inside, so
/// a list takes the marks its items can carry. Under `personal` the redactor rewrites text and bytes only
/// (integers only where they equal a known account id or token), so a list of integers, booleans or doubles
/// cannot be personal; a struct can, for the text it holds, and a result for its text. Booleans, bytes,
/// floats and doubles take no mark: the redactor has no pseudonym for them.
fn check_sensitivity(kind: &FieldKind, sensitive: Sensitivity) -> bool {
    if let FieldKind::List { items } = kind {
        return check_sensitivity(items, sensitive);
    }
    match sensitive {
        Sensitivity::None => true,
        Sensitivity::Secret => matches!(
            kind,
            FieldKind::String
                | FieldKind::Bytes
                | FieldKind::Blob { .. }
                | FieldKind::Int { .. }
                | FieldKind::Result
                | FieldKind::Struct { .. }
                | FieldKind::Any
        ),
        Sensitivity::AccountId => matches!(kind, FieldKind::Int { .. } | FieldKind::String),
        Sensitivity::Personal => matches!(
            kind,
            FieldKind::String | FieldKind::Bytes | FieldKind::Result | FieldKind::Struct { .. }
        ),
    }
}

fn build_field(doc: &FieldDoc, file: &Path, key: &str, issues: &mut Issues) -> Option<FieldDef> {
    let before = issues.0.len();
    if !is_snake(&doc.name) {
        issues.push(
            file,
            key,
            format!("field name `{}` is not snake_case", doc.name),
        );
    }
    if RESERVED_FIELD_NAMES.contains(&doc.name.as_str()) {
        issues.push(
            file,
            key,
            format!("field name `{}` is reserved for generated code", doc.name),
        );
    }
    let attrs = KindAttrs {
        kind: doc.kind,
        int: doc.int,
        message: doc.message.as_deref(),
        codec: doc.codec.as_deref(),
        enum_name: doc.enum_name.as_deref(),
        items: doc.items.as_ref(),
    };
    let kind = build_kind(&attrs, file, key, issues)?;
    if let Some(force) = doc.force_wire {
        match &kind {
            FieldKind::Int { ty, .. } => {
                if force == ForceWire::Zigzag && *ty == IntType::U64 {
                    issues.push(file, key, "force_wire zigzag cannot carry every u64 value");
                }
            }
            _ => issues.push(file, key, "force_wire only applies to int fields"),
        }
    }
    if doc.repeated && doc.optional {
        issues.push(
            file,
            key,
            "a repeated field is already optional; drop `optional`",
        );
    }
    if doc.repeated && doc.const_value.is_some() {
        issues.push(file, key, "a repeated field cannot have a const");
    }
    if doc.repeated && kind == FieldKind::EnvelopePayload {
        issues.push(file, key, "an envelope payload cannot be repeated");
    }
    if !check_sensitivity(&kind, doc.sensitive) {
        issues.push(
            file,
            key,
            format!(
                "sensitive: {} does not apply to kind {} (mark the nested fields instead)",
                doc.sensitive,
                kind.name()
            ),
        );
    }
    if doc.free_text && (doc.sensitive != Sensitivity::Personal || kind != FieldKind::String) {
        issues.push(
            file,
            key,
            "free_text applies to string fields marked personal only",
        );
    }
    let const_value = match &doc.const_value {
        Some(value) => build_const(value, &kind, file, &format!("{key}.const"), issues),
        None => None,
    };
    // A default is what an absent field holds, so a field that may be absent in another way takes none.
    if doc.default.is_some() {
        if doc.const_value.is_some() {
            issues.push(
                file,
                key,
                "a field with a const takes no default (the const is its default)",
            );
        }
        if doc.optional {
            issues.push(
                file,
                key,
                "an optional field takes no default (absent is `None`)",
            );
        }
        if doc.repeated {
            issues.push(file, key, "a repeated field takes no default");
        }
    }
    let default = match &doc.default {
        Some(value) => build_default(value, &kind, file, &format!("{key}.default"), issues),
        None => None,
    };
    if issues.0.len() != before {
        return None;
    }
    Some(FieldDef {
        num: doc.num,
        name: doc.name.clone(),
        kind,
        force_wire: doc.force_wire,
        optional: doc.optional,
        repeated: doc.repeated,
        const_value,
        default,
        sensitive: doc.sensitive,
        free_text: doc.free_text,
        notes: doc.notes.trim().to_owned(),
    })
}

fn build_unnumbered(
    doc: &UnnumberedDoc,
    file: &Path,
    key: &str,
    issues: &mut Issues,
) -> Option<UnnumberedField> {
    if !is_snake(&doc.name) {
        issues.push(
            file,
            key,
            format!("field name `{}` is not snake_case", doc.name),
        );
        return None;
    }
    let attrs = KindAttrs {
        kind: doc.kind,
        int: doc.int,
        message: doc.message.as_deref(),
        codec: doc.codec.as_deref(),
        enum_name: None,
        items: doc.items.as_ref(),
    };
    let kind = build_kind(&attrs, file, key, issues)?;
    Some(UnnumberedField {
        name: doc.name.clone(),
        kind,
        notes: doc.notes.trim().to_owned(),
    })
}

fn build_message(
    name: &str,
    doc: &MessageDoc,
    file: &Path,
    issues: &mut Issues,
) -> Option<MessageDef> {
    let before = issues.0.len();
    if !is_screaming_snake(name) {
        issues.push(file, name, "message names are SCREAMING_SNAKE_CASE");
    }
    let mut fields: Vec<FieldDef> = Vec::with_capacity(doc.fields.len());
    let mut names: BTreeMap<&str, String> = BTreeMap::new();
    let mut last_num: Option<(u32, usize)> = None;
    for (index, field_doc) in doc.fields.iter().enumerate() {
        let key = format!("{name}.fields[{index}]");
        if let Some((prev, prev_index)) = last_num {
            if field_doc.num == prev {
                issues.push(
                    file,
                    &key,
                    format!(
                        "field number {} is used twice (also {name}.fields[{prev_index}])",
                        field_doc.num
                    ),
                );
            } else if field_doc.num < prev {
                issues.push(
                    file,
                    &key,
                    format!(
                        "fields must be listed by ascending number ({} comes after {prev})",
                        field_doc.num
                    ),
                );
            }
        }
        last_num = Some((field_doc.num, index));
        if let Some(other) = names.insert(&field_doc.name, key.clone()) {
            issues.push(
                file,
                &key,
                format!(
                    "field name `{}` is used twice (also {other})",
                    field_doc.name
                ),
            );
        }
        if let Some(field) = build_field(field_doc, file, &key, issues) {
            fields.push(field);
        }
    }
    let mut unnumbered = Vec::new();
    for (index, field_doc) in doc.unnumbered_fields.iter().enumerate() {
        let key = format!("{name}.unnumbered_fields[{index}]");
        if let Some(other) = names.insert(&field_doc.name, key.clone()) {
            issues.push(
                file,
                &key,
                format!(
                    "field name `{}` is used twice (also {other})",
                    field_doc.name
                ),
            );
        }
        if let Some(field) = build_unnumbered(field_doc, file, &key, issues) {
            unnumbered.push(field);
        }
    }

    let envelope = doc.envelope.as_ref().map(|env| EnvelopeDef {
        payload_field: env.payload_field,
        type_field: env.type_field,
        inner: env.inner.clone(),
    });
    let key = format!("{name}.envelope");
    if let Some(env) = &envelope {
        match fields.iter().find(|f| f.num == env.payload_field) {
            Some(f) if f.kind == FieldKind::EnvelopePayload => {}
            Some(f) => issues.push(
                file,
                &key,
                format!(
                    "payload_field {} (`{}`) must have kind envelope_payload",
                    env.payload_field, f.name
                ),
            ),
            None => issues.push(
                file,
                &key,
                format!("payload_field {} is not a field", env.payload_field),
            ),
        }
        match fields.iter().find(|f| f.num == env.type_field) {
            Some(f)
                if matches!(
                    f.kind,
                    FieldKind::Int {
                        ty: IntType::U32,
                        ..
                    }
                ) && !f.repeated => {}
            Some(f) => issues.push(
                file,
                &key,
                format!(
                    "type_field {} (`{}`) must be a non-repeated int field of type u32",
                    env.type_field, f.name
                ),
            ),
            None => issues.push(
                file,
                &key,
                format!("type_field {} is not a field", env.type_field),
            ),
        }
        if env.inner.is_empty() {
            issues.push(file, &key, "inner lists no inner types");
        }
        let mut seen = BTreeSet::new();
        for inner in &env.inner {
            if !seen.insert(inner) {
                issues.push(file, &key, format!("inner type {inner} is listed twice"));
            }
        }
        // The generated envelope counts one budget slot per field of its own, and a struct or list holds
        // more.
        for field in fields
            .iter()
            .filter(|f| matches!(f.kind, FieldKind::Struct { .. } | FieldKind::List { .. }))
        {
            issues.push(
                file,
                format!("{name}.fields (num {})", field.num),
                "an envelope cannot have struct or list fields of its own",
            );
        }
    }
    for field in &fields {
        if field.kind == FieldKind::EnvelopePayload
            && envelope
                .as_ref()
                .is_none_or(|env| env.payload_field != field.num)
        {
            issues.push(
                file,
                format!("{name}.fields (num {})", field.num),
                "envelope_payload fields need an `envelope:` whose payload_field names them",
            );
        }
    }

    let mut examples = Vec::new();
    for (index, example) in doc.examples.iter().enumerate() {
        let key = format!("{name}.examples[{index}]");
        match decode_hex(&example.hex) {
            Some(bytes) if bytes.len() >= 9 => {
                let total = bytes
                    .get(0..4)
                    .and_then(|b| b.try_into().ok())
                    .map(u32::from_le_bytes)
                    .unwrap_or_default();
                if usize::try_from(total).ok() != bytes.len().checked_sub(4) {
                    issues.push(
                        file,
                        &key,
                        format!(
                            "header total {total} does not match the {} example bytes",
                            bytes.len()
                        ),
                    );
                }
                examples.push(Example {
                    bytes,
                    note: example.note.trim().to_owned(),
                    clean: example.clean,
                });
            }
            Some(_) => issues.push(
                file,
                &key,
                "an example needs at least the 8-byte header and the end marker",
            ),
            None => issues.push(
                file,
                &key,
                "hex must be pairs of hex digits (whitespace allowed)",
            ),
        }
    }

    if issues.0.len() != before {
        return None;
    }
    Some(MessageDef {
        name: name.to_owned(),
        role: MessageRole::Struct,
        fields,
        unnumbered_fields: unnumbered,
        envelope,
        unknown_fields_sensitive: doc.unknown_fields_sensitive,
        examples,
        notes: doc.notes.trim().to_owned(),
        cite: doc.cite.trim().to_owned(),
        file: file.to_path_buf(),
    })
}

fn build_type(
    name: &str,
    doc: &TypeDoc,
    scope: TypeScope,
    file: &Path,
    issues: &mut Issues,
) -> Option<TypeDef> {
    if !is_screaming_snake(name) {
        issues.push(file, name, "type names are SCREAMING_SNAKE_CASE");
        return None;
    }
    let Some(id) = parse_type_id(&doc.id) else {
        issues.push(
            file,
            format!("{name}.id"),
            format!(
                "`{}` is not a type id; write 0x and eight hex digits, e.g. \"0x0609C1E0\"",
                doc.id
            ),
        );
        return None;
    };
    let exe = match &doc.provenance.exe {
        Some(exe) => Some(build_exe_provenance(name, exe, file, issues)?),
        None => None,
    };
    Some(TypeDef {
        name: name.to_owned(),
        id,
        scope,
        direction: doc.direction,
        connection: doc.connection,
        also_on: doc.also_on.clone(),
        provenance: Provenance {
            source: doc.provenance.source.trim().to_owned(),
            exe_hits: doc.provenance.exe_hits,
            verified_on: doc.provenance.verified_on.clone(),
            exe,
        },
        notes: doc.notes.trim().to_owned(),
    })
}

/// An address in `provenance.exe`: `0x` and 1 to 16 hex digits.
fn exe_address(text: &str, file: &Path, key: String, issues: &mut Issues) -> Option<u64> {
    let address = parse_hex_u64(text);
    if address.is_none() {
        issues.push(
            file,
            key,
            format!("`{text}` is not an address; write 0x and 1 to 16 hex digits"),
        );
    }
    address
}

fn build_exe_provenance(
    name: &str,
    doc: &ExeProvenanceDoc,
    file: &Path,
    issues: &mut Issues,
) -> Option<ExeProvenance> {
    let before = issues.0.len();
    let key = |what: &str| format!("{name}.provenance.exe.{what}");
    let one = |what: &str, text: &Option<String>, issues: &mut Issues| {
        text.as_deref()
            .and_then(|text| exe_address(text, file, key(what), issues))
    };
    let many = |what: &str, texts: &[String], issues: &mut Issues| -> Vec<u64> {
        texts
            .iter()
            .enumerate()
            .filter_map(|(index, text)| {
                exe_address(text, file, format!("{}[{index}]", key(what)), issues)
            })
            .collect()
    };
    let exe = ExeProvenance {
        ctor: one("ctor", &doc.ctor, issues),
        vtable: one("vtable", &doc.vtable, issues),
        struct_vtable: one("struct_vtable", &doc.struct_vtable, issues),
        schema_builder: one("schema_builder", &doc.schema_builder, issues),
        handlers: many("handlers", &doc.handlers, issues),
        builders: many("builders", &doc.builders, issues),
    };
    (issues.0.len() == before).then_some(exe)
}

fn build_enum(name: &str, doc: &EnumDoc, file: &Path, issues: &mut Issues) -> Option<EnumDef> {
    let before = issues.0.len();
    if !is_snake(name) {
        issues.push(file, name, "enum names are snake_case");
    }
    let mut values: Vec<EnumValue> = Vec::new();
    for (value_name, value_doc) in &doc.values.0 {
        let key = format!("{name}.values.{value_name}");
        if !is_snake(value_name) {
            issues.push(file, &key, "enum value names are snake_case");
        }
        let (value, notes) = match value_doc {
            EnumValueDoc::Bare(v) => (i128::from(*v), String::new()),
            EnumValueDoc::Full(full) => (i128::from(full.value), full.notes.trim().to_owned()),
        };
        if !doc.repr.contains(value) {
            issues.push(file, &key, format!("{value} does not fit {}", doc.repr));
        }
        if let Some(other) = values.iter().find(|v| v.value == value) {
            issues.push(
                file,
                &key,
                format!("value {value} is already named `{}`", other.name),
            );
        }
        values.push(EnumValue {
            name: value_name.clone(),
            value,
            notes,
        });
    }
    if issues.0.len() != before {
        return None;
    }
    values.sort_by_key(|v| v.value);
    Some(EnumDef {
        name: name.to_owned(),
        repr: doc.repr,
        values,
        notes: doc.notes.trim().to_owned(),
        cite: doc.cite.trim().to_owned(),
    })
}

fn build_blob(name: &str, doc: &BlobDoc, file: &Path, issues: &mut Issues) -> Option<BlobDef> {
    if !is_upper_camel(name) {
        issues.push(file, name, "blob codec names are UpperCamelCase");
        return None;
    }
    if doc.wraps.is_some() != doc.transform.is_some() {
        issues.push(file, name, "`wraps` and `transform` go together");
        return None;
    }
    if doc.transform.is_some() && !doc.marks.is_empty() {
        issues.push(
            file,
            format!("{name}.marks"),
            "marks go on the layout a transform wraps, which this blob takes them from",
        );
        return None;
    }
    let mut marks = Vec::new();
    for (index, mark) in doc.marks.iter().enumerate() {
        if !matches!(mark.sensitive, Sensitivity::Personal | Sensitivity::Secret) {
            issues.push(
                file,
                format!("{name}.marks[{index}]"),
                format!(
                    "a blob part is marked personal or secret (it is overwritten in place), not {}",
                    mark.sensitive
                ),
            );
            return None;
        }
        if doc.marks[..index].iter().any(|m| m.part == mark.part) {
            issues.push(
                file,
                format!("{name}.marks[{index}]"),
                format!("part {} is marked twice", mark.part),
            );
            return None;
        }
        marks.push(BlobMark {
            part: mark.part,
            sensitive: mark.sensitive,
            notes: mark.notes.trim().to_owned(),
        });
    }
    Some(BlobDef {
        name: name.to_owned(),
        layout: doc.layout.trim().to_owned(),
        enum_name: doc.enum_name.clone(),
        wraps: doc.wraps.clone(),
        transform: doc.transform,
        marks,
        notes: doc.notes.trim().to_owned(),
        cite: doc.cite.trim().to_owned(),
    })
}

/// One entry of `netevents.yaml`: a name the client compares (not empty, no whitespace), the handling
/// component, and parameter lists of known kinds, none listed twice on one side.
fn build_net_event(
    name: &str,
    doc: &NetEventDoc,
    file: &Path,
    issues: &mut Issues,
) -> Option<NetEventDef> {
    let before = issues.0.len();
    if name.is_empty() || name.contains(char::is_whitespace) {
        issues.push(
            file,
            format!("{name:?}"),
            "a net event name is the string the client compares: not empty, without whitespace",
        );
    }
    let mut lists = |side: &str, docs: &[Vec<String>]| -> Vec<Vec<ParamKind>> {
        let mut lists: Vec<Vec<ParamKind>> = Vec::with_capacity(docs.len());
        for (index, words) in docs.iter().enumerate() {
            let key = format!("{name}.{side}[{index}]");
            let list: Vec<ParamKind> = words
                .iter()
                .enumerate()
                .filter_map(|(at, word)| {
                    let kind = ParamKind::parse(word);
                    if kind.is_none() {
                        let words: Vec<&str> = ParamKind::ALL.map(ParamKind::as_str).to_vec();
                        issues.push(
                            file,
                            format!("{key}[{at}]"),
                            format!(
                                "unknown parameter kind `{word}`; the kinds are {}",
                                words.join(" ")
                            ),
                        );
                    }
                    kind
                })
                .collect();
            if list.len() == words.len()
                && let Some(first) = lists.iter().position(|other| *other == list)
            {
                issues.push(
                    file,
                    &key,
                    format!("the same parameter list as {side}[{first}]"),
                );
            }
            lists.push(list);
        }
        lists
    };
    let params_handled = lists("params_handled", &doc.params_handled);
    let params_sent = lists("params_sent", &doc.params_sent);
    if issues.0.len() != before {
        return None;
    }
    Some(NetEventDef {
        name: name.to_owned(),
        component: doc.component,
        params_handled,
        params_sent,
        notes: doc.notes.trim().to_owned(),
    })
}

/// Loads and validates one schema set directory.
pub(crate) fn load_set(dir: &Path) -> Result<SchemaSet, LoadError> {
    let mut issues = Issues::default();
    let dir_name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();

    let schema_file = dir.join("schema.yaml");
    let meta = match read_yaml::<SetDoc>(&schema_file, &mut issues)? {
        Some(doc) => {
            if doc.name != dir_name {
                issues.push(
                    &schema_file,
                    "name",
                    format!(
                        "set name `{}` must equal its directory name `{dir_name}`",
                        doc.name
                    ),
                );
            }
            SetMeta {
                name: doc.name,
                description: doc.description.trim().to_owned(),
                status: doc.status,
                source: doc.source.trim().to_owned(),
                notes: doc.notes.trim().to_owned(),
            }
        }
        None => SetMeta {
            name: dir_name.clone(),
            description: String::new(),
            status: crate::model::Status::Provisional,
            source: String::new(),
            notes: String::new(),
        },
    };

    // Type tables.
    let mut types: BTreeMap<String, TypeDef> = BTreeMap::new();
    let mut type_files: BTreeMap<String, PathBuf> = BTreeMap::new();
    for (file_name, scope) in [
        ("types.yaml", TypeScope::TopLevel),
        ("inner_types.yaml", TypeScope::Inner),
    ] {
        let file = dir.join(file_name);
        if scope == TypeScope::Inner && !file.exists() {
            continue;
        }
        let Some(docs) = read_yaml::<OrderedMap<TypeDoc>>(&file, &mut issues)? else {
            continue;
        };
        for (name, doc) in &docs.0 {
            let Some(def) = build_type(name, doc, scope, &file, &mut issues) else {
                continue;
            };
            if let Some(other) = type_files.get(name) {
                issues.push(
                    &file,
                    name,
                    format!("type name is already defined in {}", other.display()),
                );
                continue;
            }
            type_files.insert(name.clone(), file.clone());
            types.insert(name.clone(), def);
        }
    }
    let mut top_by_id: BTreeMap<u32, String> = BTreeMap::new();
    for def in types.values().filter(|t| t.scope == TypeScope::TopLevel) {
        if let Some(other) = top_by_id.insert(def.id, def.name.clone()) {
            let file = type_files.get(&def.name).cloned().unwrap_or_default();
            issues.push(
                &file,
                format!("{}.id", def.name),
                format!("type id 0x{:08X} is also used by {other}", def.id),
            );
        }
    }
    // Inner ids may repeat across envelopes; an embedded struct of such an id reads as the first by name.
    let mut inner_by_id: BTreeMap<u32, String> = BTreeMap::new();
    for def in types.values().filter(|t| t.scope == TypeScope::Inner) {
        inner_by_id
            .entry(def.id)
            .or_insert_with(|| def.name.clone());
    }

    // Messages.
    let mut messages: BTreeMap<String, MessageDef> = BTreeMap::new();
    let message_dir = dir.join("messages");
    for file in yaml_files(&message_dir)? {
        let Some(docs) = read_yaml::<OrderedMap<MessageDoc>>(&file, &mut issues)? else {
            continue;
        };
        for (name, doc) in &docs.0 {
            if let Some(existing) = messages.get(name) {
                issues.push(
                    &file,
                    name,
                    format!("message is already defined in {}", existing.file.display()),
                );
                continue;
            }
            if let Some(def) = build_message(name, doc, &file, &mut issues) {
                messages.insert(name.clone(), def);
            }
        }
    }

    // Enums and blobs.
    let mut enums: BTreeMap<String, EnumDef> = BTreeMap::new();
    for file in yaml_files(&dir.join("enums"))? {
        let Some(docs) = read_yaml::<OrderedMap<EnumDoc>>(&file, &mut issues)? else {
            continue;
        };
        for (name, doc) in &docs.0 {
            if enums.contains_key(name) {
                issues.push(&file, name, "enum is defined twice");
                continue;
            }
            if let Some(def) = build_enum(name, doc, &file, &mut issues) {
                enums.insert(name.clone(), def);
            }
        }
    }
    let mut blobs: BTreeMap<String, BlobDef> = BTreeMap::new();
    let blob_file = dir.join("blobs.yaml");
    if blob_file.exists()
        && let Some(docs) = read_yaml::<OrderedMap<BlobDoc>>(&blob_file, &mut issues)?
    {
        for (name, doc) in &docs.0 {
            if let Some(def) = build_blob(name, doc, &blob_file, &mut issues) {
                blobs.insert(name.clone(), def);
            }
        }
    }
    let mut net_events: BTreeMap<String, NetEventDef> = BTreeMap::new();
    let net_event_file = dir.join("netevents.yaml");
    if net_event_file.exists()
        && let Some(docs) = read_yaml::<OrderedMap<NetEventDoc>>(&net_event_file, &mut issues)?
    {
        for (name, doc) in &docs.0 {
            if let Some(def) = build_net_event(name, doc, &net_event_file, &mut issues) {
                net_events.insert(name.clone(), def);
            }
        }
    }

    // Cross references.
    cross_check(
        &types,
        &type_files,
        &mut messages,
        &blobs,
        &enums,
        &blob_file,
        &mut issues,
    );
    check_hints(&messages, &mut issues);

    issues.into_result(SchemaSet {
        meta,
        dir: dir.to_path_buf(),
        types,
        messages,
        blobs,
        enums,
        net_events,
        top_by_id,
        inner_by_id,
    })
}

/// Checks that every Float and Result field ([`FieldKind::hinted`]) can be hinted: a parse asks for its
/// hint by the type id of the sequence it reads ([`MessageRole`]), so such a field must sit in a type with
/// an id, and the types that share an id must agree on how each field they both name is read.
fn check_hints(messages: &BTreeMap<String, MessageDef>, issues: &mut Issues) {
    let hinted_field =
        |msg: &MessageDef, field: &FieldDef| format!("{}.fields (num {})", msg.name, field.num);
    let mut by_id: BTreeMap<u32, Vec<&MessageDef>> = BTreeMap::new();
    for msg in messages.values() {
        match msg.type_id() {
            Some(id) => by_id.entry(id).or_default().push(msg),
            None => {
                for field in &msg.fields {
                    if let Some(kind) = field.kind.hinted() {
                        issues.push(
                            &msg.file,
                            hinted_field(msg, field),
                            format!(
                                "kind {} needs a type id for its hint, and {} has none: make it a type and \
                                 embed it as a `struct`",
                                kind.name(),
                                msg.name
                            ),
                        );
                    }
                }
            }
        }
    }
    // One id, one hint table entry per field: types that share an id must read their common fields alike.
    let reading = |kind: &FieldKind| match kind.hinted() {
        Some(hinted) => format!("{} (hinted {})", kind.name(), hinted.name()),
        None => format!("{} (unhinted)", kind.name()),
    };
    for (id, defs) in by_id {
        for (index, a) in defs.iter().enumerate() {
            for b in defs.iter().skip(index + 1) {
                for field in &b.fields {
                    let Some(theirs) = a.field(field.num) else {
                        continue;
                    };
                    if theirs.kind.hinted() != field.kind.hinted() {
                        issues.push(
                            &b.file,
                            hinted_field(b, field),
                            format!(
                                "type 0x{id:08X} is also {}, whose field {} is {}, here {}: a hinted parse \
                                 cannot read it both ways",
                                a.name,
                                field.num,
                                reading(&theirs.kind),
                                reading(&field.kind)
                            ),
                        );
                    }
                }
            }
        }
    }
}

fn cross_check(
    types: &BTreeMap<String, TypeDef>,
    type_files: &BTreeMap<String, PathBuf>,
    messages: &mut BTreeMap<String, MessageDef>,
    blobs: &BTreeMap<String, BlobDef>,
    enums: &BTreeMap<String, EnumDef>,
    blob_file: &Path,
    issues: &mut Issues,
) {
    // Field references, list items included.
    let mut referenced_structs: BTreeSet<String> = BTreeSet::new();
    let mut embedded: BTreeSet<String> = BTreeSet::new();
    for msg in messages.values() {
        let kinds = msg
            .fields
            .iter()
            .map(|f| (format!("{}.fields (num {})", msg.name, f.num), &f.kind))
            .chain(msg.unnumbered_fields.iter().map(|f| {
                (
                    format!("{}.unnumbered_fields ({})", msg.name, f.name),
                    &f.kind,
                )
            }))
            .flat_map(|(key, kind)| kind.with_items().map(move |k| (key.clone(), k)));
        for (key, kind) in kinds {
            match kind {
                FieldKind::Message { name } => {
                    if messages.contains_key(name) {
                        referenced_structs.insert(name.clone());
                    } else {
                        issues.push(&msg.file, &key, format!("unknown message `{name}`"));
                    }
                }
                FieldKind::Struct {
                    message: Some(name),
                } => {
                    if messages.contains_key(name) {
                        embedded.insert(name.clone());
                    } else {
                        issues.push(&msg.file, &key, format!("unknown message `{name}`"));
                    }
                }
                FieldKind::Blob { codec } if !blobs.contains_key(codec) => {
                    issues.push(
                        &msg.file,
                        &key,
                        format!("unknown blob codec `{codec}` (see blobs.yaml)"),
                    );
                }
                FieldKind::Int {
                    enum_name: Some(name),
                    ..
                } if !enums.contains_key(name) => {
                    issues.push(&msg.file, &key, format!("unknown enum `{name}`"));
                }
                _ => {}
            }
        }
    }

    // Roles.
    for msg in messages.values_mut() {
        msg.role = match types.get(&msg.name) {
            Some(def) if def.scope == TypeScope::TopLevel => MessageRole::TopLevel(def.id),
            Some(def) => MessageRole::Inner(def.id),
            // A `struct` field naming a message without a type id is reported at the field, below.
            None if referenced_structs.contains(&msg.name) || embedded.contains(&msg.name) => {
                MessageRole::Struct
            }
            None => {
                issues.push(
                    &msg.file,
                    &msg.name,
                    "message is not in types.yaml or inner_types.yaml and no field references it",
                );
                MessageRole::Struct
            }
        };
        if !msg.examples.is_empty() && !matches!(msg.role, MessageRole::TopLevel(_)) {
            issues.push(
                &msg.file,
                format!("{}.examples", msg.name),
                "examples are only kept on top-level types",
            );
        }
        if let MessageRole::TopLevel(id) = msg.role {
            for (index, example) in msg.examples.iter().enumerate() {
                let example_id = example
                    .bytes
                    .get(4..8)
                    .and_then(|b| b.try_into().ok())
                    .map(u32::from_le_bytes);
                if example_id != Some(id) {
                    issues.push(
                        &msg.file,
                        format!("{}.examples[{index}]", msg.name),
                        format!("example type id does not match 0x{id:08X}"),
                    );
                }
            }
        }
    }
    // An embedded struct carries its type id on the wire, so the message it names needs one.
    for msg in messages.values() {
        for field in &msg.fields {
            for kind in field.kind.with_items() {
                if let FieldKind::Struct {
                    message: Some(name),
                } = kind
                    && messages
                        .get(name)
                        .is_some_and(|def| def.role == MessageRole::Struct)
                {
                    issues.push(
                        &msg.file,
                        format!("{}.fields (num {})", msg.name, field.num),
                        format!(
                            "kind struct embeds `{name}`, which has no type id; list it in types.yaml or \
                             inner_types.yaml"
                        ),
                    );
                }
            }
        }
    }
    let type_file = |name: &str| type_files.get(name).cloned().unwrap_or_default();
    for def in types.values() {
        if !messages.contains_key(&def.name) {
            issues.push(
                &type_file(&def.name),
                &def.name,
                format!(
                    "type 0x{:08X} has no message definition; add `{}: {{fields: []}}` to a messages/*.yaml file",
                    def.id, def.name
                ),
            );
        }
    }

    // Envelopes. An envelope may carry a top-level type too, for an id that travels both ways.
    let mut carried: BTreeSet<&str> = embedded.iter().map(String::as_str).collect();
    for msg in messages.values() {
        let Some(env) = &msg.envelope else { continue };
        let key = format!("{}.envelope.inner", msg.name);
        let mut ids: BTreeMap<u32, &str> = BTreeMap::new();
        for inner in &env.inner {
            match types.get(inner) {
                Some(def) => {
                    carried.insert(inner);
                    if let Some(other) = ids.insert(def.id, inner) {
                        issues.push(
                            &msg.file,
                            &key,
                            format!("inner types {other} and {inner} share id 0x{:08X}", def.id),
                        );
                    }
                }
                None => issues.push(&msg.file, &key, format!("unknown inner type `{inner}`")),
            }
        }
    }
    for def in types.values().filter(|t| t.scope == TypeScope::Inner) {
        if !carried.contains(def.name.as_str()) {
            issues.push(
                &type_file(&def.name),
                &def.name,
                "inner type is not listed in any envelope's `inner`, and no `struct` field embeds it",
            );
        }
    }

    // Struct cycles (a nested or embedded message containing itself cannot be generated as a plain
    // struct).
    for start in messages.keys() {
        let mut stack: Vec<(&str, Vec<&str>)> = vec![(start.as_str(), vec![start.as_str()])];
        let mut visited: BTreeSet<&str> = BTreeSet::new();
        while let Some((name, path)) = stack.pop() {
            let Some(msg) = messages.get(name) else {
                continue;
            };
            for kind in msg.fields.iter().flat_map(|f| f.kind.with_items()) {
                if let FieldKind::Message { name: next }
                | FieldKind::Struct {
                    message: Some(next),
                } = kind
                {
                    if next == start {
                        let mut cycle = path.clone();
                        cycle.push(next);
                        issues.push(
                            &msg.file,
                            start,
                            format!("nested messages form a cycle: {}", cycle.join(" -> ")),
                        );
                        stack.clear();
                        break;
                    }
                    if visited.insert(next.as_str()) {
                        let mut next_path = path.clone();
                        next_path.push(next);
                        stack.push((next.as_str(), next_path));
                    }
                }
            }
        }
    }

    // Blob references.
    for blob in blobs.values() {
        if let Some(name) = &blob.enum_name
            && !enums.contains_key(name)
        {
            issues.push(
                blob_file,
                format!("{}.enum", blob.name),
                format!("unknown enum `{name}`"),
            );
        }
        let mut seen = BTreeSet::new();
        let mut current = blob;
        while let Some(next) = &current.wraps {
            if !seen.insert(current.name.as_str()) {
                issues.push(
                    blob_file,
                    format!("{}.wraps", blob.name),
                    "blob codecs wrap each other in a cycle",
                );
                break;
            }
            match blobs.get(next) {
                Some(next_blob) => current = next_blob,
                None => {
                    issues.push(
                        blob_file,
                        format!("{}.wraps", current.name),
                        format!("unknown blob codec `{next}`"),
                    );
                    break;
                }
            }
        }
    }
}

fn build_key_location(
    doc: &KeyLocationDoc,
    expected_len: u32,
    file: &Path,
    key: &str,
    issues: &mut Issues,
) -> Option<KeyLocation> {
    let before = issues.0.len();
    if !is_safe_relative(&doc.file) {
        issues.push(
            file,
            format!("{key}.file"),
            "must be a relative path inside the install directory",
        );
    }
    let offset = parse_hex_u64(&doc.offset);
    if offset.is_none() {
        issues.push(
            file,
            format!("{key}.offset"),
            "write the file offset as 0x followed by hex digits",
        );
    }
    if doc.len != expected_len {
        issues.push(
            file,
            format!("{key}.len"),
            format!("the cipher needs {expected_len} bytes, not {}", doc.len),
        );
    }
    let sha256 = normalize_sha256(&doc.sha256);
    if sha256.is_none() {
        issues.push(file, format!("{key}.sha256"), "must be 64 hex digits");
    }
    if issues.0.len() != before {
        return None;
    }
    Some(KeyLocation {
        source: doc.source,
        file: doc.file.clone(),
        offset: offset?,
        len: doc.len,
        sha256: sha256?,
    })
}

/// Loads and validates one profile file (cross-checks against schema sets happen in the catalog).
pub(crate) fn load_profile(path: &Path) -> Result<Profile, LoadError> {
    let mut issues = Issues::default();
    let Some(doc) = read_yaml::<ProfileDoc>(path, &mut issues)? else {
        return Err(LoadError::Invalid { issues: issues.0 });
    };
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    if doc.build != stem {
        issues.push(
            path,
            "build",
            format!("build `{}` must equal the file name `{stem}`", doc.build),
        );
    }
    if doc.manifest_version.trim().is_empty() {
        issues.push(path, "manifest_version", "must not be empty");
    }
    let mut executables = BTreeMap::new();
    for (file, digest) in &doc.executables.0 {
        let key = format!("executables.{file}");
        if !is_safe_relative(file) {
            issues.push(
                path,
                &key,
                "must be a relative path inside the install directory",
            );
        }
        match normalize_sha256(digest) {
            Some(d) => {
                executables.insert(file.clone(), d);
            }
            None => issues.push(path, &key, "must be a SHA-256 digest (64 hex digits)"),
        }
    }
    if doc.version_check.value.trim().is_empty() {
        issues.push(path, "version_check.value", "must not be empty");
    }
    let framing_doc = &doc.framing;
    let key = build_key_location(
        &framing_doc.key,
        framing_doc.cipher.key_len(),
        path,
        "framing.key",
        &mut issues,
    );
    let iv = build_key_location(
        &framing_doc.iv,
        framing_doc.cipher.iv_len(),
        path,
        "framing.iv",
        &mut issues,
    );
    let exe_registry = doc.exe_registry.as_ref().map(|reg| {
        let mut unnamed = BTreeMap::new();
        for (id_text, hits) in &reg.unnamed.0 {
            let key = format!("exe_registry.unnamed.{id_text}");
            match parse_type_id(id_text) {
                Some(id) if *hits > 0 => {
                    unnamed.insert(id, *hits);
                }
                Some(_) => issues.push(path, &key, "hit count must be at least 1"),
                None => issues.push(path, &key, "write ids as 0x and eight hex digits"),
            }
        }
        if usize::try_from(reg.total).is_ok_and(|total| total < unnamed.len()) {
            issues.push(
                path,
                "exe_registry.total",
                "is smaller than the number of unnamed ids",
            );
        }
        ExeRegistry {
            source: reg.source.trim().to_owned(),
            total: reg.total,
            unnamed,
        }
    });
    let (Some(key), Some(iv)) = (key, iv) else {
        return Err(LoadError::Invalid { issues: issues.0 });
    };
    let profile = Profile {
        build: doc.build,
        manifest_version: doc.manifest_version.trim().to_owned(),
        status: doc.status,
        schema_set: doc.schema_set,
        executables,
        version_check: VersionCheck {
            value: doc.version_check.value.trim().to_owned(),
            status: doc.version_check.status,
            rule: doc.version_check.rule.trim().to_owned(),
        },
        framing: Framing {
            cipher: framing_doc.cipher,
            padding: framing_doc.padding,
            compression: framing_doc.compression,
            key,
            iv,
            status: framing_doc.status,
            notes: framing_doc.notes.trim().to_owned(),
        },
        exe_registry,
        notes: doc.notes.trim().to_owned(),
        file: path.to_path_buf(),
    };
    issues.into_result(profile)
}

/// Profiles by build id and schema sets by name.
pub(crate) type LoadedCatalog = (BTreeMap<String, Profile>, BTreeMap<String, SchemaSet>);

/// Loads every schema set under `<root>/schemas` and every profile under `<root>/profiles`, then checks the
/// references between them.
pub(crate) fn load_catalog(root: &Path) -> Result<LoadedCatalog, LoadError> {
    let mut issues = Issues::default();
    let schemas_dir = root.join("schemas");
    let mut sets = BTreeMap::new();
    let entries = fs::read_dir(&schemas_dir).map_err(|source| LoadError::Io {
        path: schemas_dir.clone(),
        source,
    })?;
    let mut set_dirs = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|source| LoadError::Io {
            path: schemas_dir.clone(),
            source,
        })?;
        if entry.path().is_dir() {
            set_dirs.push(entry.path());
        }
    }
    set_dirs.sort();
    let set_dir_names: BTreeSet<String> = set_dirs
        .iter()
        .filter_map(|d| d.file_name().map(|n| n.to_string_lossy().into_owned()))
        .collect();
    for dir in set_dirs {
        match load_set(&dir) {
            Ok(set) => {
                sets.insert(set.name().to_owned(), set);
            }
            Err(LoadError::Invalid { issues: found }) => issues.extend(Issues(found)),
            Err(err) => return Err(err),
        }
    }

    let mut profiles: BTreeMap<String, Profile> = BTreeMap::new();
    for path in yaml_files(&root.join("profiles"))? {
        match load_profile(&path) {
            Ok(profile) => {
                profiles.insert(profile.build.clone(), profile);
            }
            Err(LoadError::Invalid { issues: found }) => issues.extend(Issues(found)),
            Err(err) => return Err(err),
        }
    }

    let mut digests: BTreeMap<&str, (&str, &str)> = BTreeMap::new();
    let mut manifests: BTreeMap<&str, &str> = BTreeMap::new();
    for profile in profiles.values() {
        if let Some(other) = manifests.insert(&profile.manifest_version, &profile.build) {
            issues.push(
                &profile.file,
                "manifest_version",
                format!("is also the manifest version of {other}; install lookups must be unique"),
            );
        }
        for (file, digest) in &profile.executables {
            if let Some((other_build, other_file)) = digests.insert(digest, (&profile.build, file))
            {
                issues.push(
                    &profile.file,
                    format!("executables.{file}"),
                    format!("digest is also listed by {other_build} ({other_file}); exe lookups must be unique"),
                );
            }
        }
        let Some(set) = sets.get(&profile.schema_set) else {
            // A set that exists but failed validation has reported its own issues already.
            if !set_dir_names.contains(&profile.schema_set) {
                issues.push(
                    &profile.file,
                    "schema_set",
                    format!("unknown schema set `{}`", profile.schema_set),
                );
            }
            continue;
        };
        if let Some(registry) = &profile.exe_registry {
            let named: BTreeMap<u32, &str> = set
                .types
                .values()
                .map(|t| (t.id, t.name.as_str()))
                .collect();
            for id in registry.unnamed.keys() {
                if let Some(name) = named.get(id) {
                    issues.push(
                        &profile.file,
                        format!("exe_registry.unnamed.0x{id:08X}"),
                        format!(
                            "id is named {name} in schema set {}; remove it here",
                            set.name()
                        ),
                    );
                }
            }
        }
    }

    issues.into_result((profiles, sets))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert!(is_screaming_snake("WORLD_CHANNEL_JOIN2"));
        assert!(!is_screaming_snake("World_Join"));
        assert!(!is_screaming_snake("A__B"));
        assert!(is_snake("unknown_0"));
        assert!(!is_snake("Unknown"));
        assert!(!is_snake("0abc"));
    }

    #[test]
    fn hex_parsing() {
        assert_eq!(parse_type_id("0x0609C1E0"), Some(0x0609_C1E0));
        assert_eq!(parse_type_id("0x609C1E0"), None);
        assert_eq!(parse_type_id("0609C1E0"), None);
        assert_eq!(parse_type_id("0x+609C1E0"), None);
        assert_eq!(parse_hex_u64("0x+10"), None);
        assert_eq!(parse_hex_u64("0x"), None);
        assert_eq!(parse_hex_u64("0x010DFED0"), Some(0x010D_FED0));
        assert_eq!(decode_hex("05 00 0f"), Some(vec![5, 0, 0x0f]));
        assert_eq!(decode_hex("5 0 1"), None);
        assert_eq!(decode_hex("+5"), None);
        assert!(is_safe_relative("Trove_x64.exe"));
        assert!(!is_safe_relative("../Trove_x64.exe"));
        assert!(!is_safe_relative("/etc/passwd"));
    }
}

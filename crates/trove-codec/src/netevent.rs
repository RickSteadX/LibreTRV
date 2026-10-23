//! The parameters of a net event: the `NetEventParams` blob in field 1 of `WORLD_NET_EVENT`
//! (`protocol/schemas/exe-103-457/blobs.yaml`, docs/research/p1-message-layer.md section 1.11).
//! troved, trove-client and trove-tools read and write it with this one codec.
//!
//! A blob is `[kind as zigzag varint][value]` pairs up to its end, with no count and no
//! terminator; [`Kind`] lists the kinds and their values (FACT, the client's readers and writers,
//! docs/research/protocol-map/net-events.md). Kind 11 is a list: `16`, the count as a tagged
//! kind-1 parameter, then that many tagged parameters of any kind. All 337,318 net events of S1
//! and s1b parse this way, with kinds 0, 1, 3 to 9 and 11 (OBSERVED, docs/research/s7-net-events.md
//! section 3.1); kinds 10 and 12 come from the exe only.
//!
//! One parameter carries no kind: the Result that `OnTransferItemResponse` sends second, a zigzag
//! code, a varint length and the text, as the message layer writes a Result (FACT, net-events.md).
//! A blob does not say where such a Result stands, so only [`parse_params_as`] reads one, where a
//! signature of a schema set's `net_events::SIGNATURES` puts it.
//!
//! Where this departs from P1's parser it says so: an empty blob is no parameters (P1's parser
//! refuses it, its encoder writes it), and parsing stops at [`MAX_PARAMS`] parameters,
//! [`MAX_PARAMS_IN_ALL`] counting those inside lists, and lists nested [`MAX_LIST_DEPTH`] deep.
//!
//! A text can hold a player's name, so [`Param::Text`] keeps it in a [`Secret`]: `Debug` shows a
//! text's length only, and [`kind_names`] and [`describe_kinds`], made for log lines, name kinds
//! and never a value.

use std::fmt;

use trove_schema::ParamKind;

use crate::secret::Secret;
use crate::wire::{Reader, Writer};

/// Most parameters read from one blob. The client's events carry at most eleven
/// (`NotifyStartQuest`); anything longer is refused rather than parsed (our own bound).
pub const MAX_PARAMS: usize = 64;

/// Most parameters read from one blob counting those inside lists, so that memory stays bounded
/// whatever the blob's size (our own bound; S1's largest list held a few vectors).
pub const MAX_PARAMS_IN_ALL: usize = 4096;

/// Deepest nesting of lists (kind 11) read: a list at the top is depth 1. S1 shows no nested list;
/// our own bound, which keeps the reader's recursion short.
pub const MAX_LIST_DEPTH: usize = 8;

/// The kind of a tagged parameter, the number in front of its value: the values of the enum
/// `net_event_param_kind` of exe-103-457, with its names. p1-103-455's enum has all of them but
/// [`Kind::Color4`] and [`Kind::Matrix`], which P1 did not know and the 103-457 exe's readers show
/// (a test pins both sets).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    /// 0, `int`: a signed integer as a zigzag varint.
    Int = 0,
    /// 1, `uint`: an unsigned integer or a bool as a varint.
    Uint = 1,
    /// 3, `int64`: a signed 64-bit integer, 8 bytes little-endian.
    Int64 = 3,
    /// 4, `string`: a varint length and the bytes.
    String = 4,
    /// 5, `f32`: 4 bytes little-endian.
    F32 = 5,
    /// 6, `f64`: 8 bytes little-endian.
    F64 = 6,
    /// 7, `vec3f`: three `f32`.
    Vec3f = 7,
    /// 8, `vec3`: three zigzag varints.
    Vec3 = 8,
    /// 9, `quaternion`: four `f32`, a unit rotation.
    Quaternion = 9,
    /// 10, `color4`: four single bytes, a colour (INFERRED).
    Color4 = 10,
    /// 11, `list`: the count as a tagged kind-1 parameter, then that many tagged parameters.
    List = 11,
    /// 12, `matrix`: a 3×3 matrix of nine `f32`.
    Matrix = 12,
}

impl Kind {
    /// Every kind, by number.
    pub const ALL: [Self; 12] = [
        Self::Int,
        Self::Uint,
        Self::Int64,
        Self::String,
        Self::F32,
        Self::F64,
        Self::Vec3f,
        Self::Vec3,
        Self::Quaternion,
        Self::Color4,
        Self::List,
        Self::Matrix,
    ];

    /// The number written in front of a parameter of this kind.
    #[must_use]
    pub const fn number(self) -> i64 {
        self as i64
    }

    /// The kind numbered `number`; `None` for 2, 13 and up, and the negative numbers, which no
    /// parameter uses.
    #[must_use]
    pub const fn from_number(number: i64) -> Option<Self> {
        Some(match number {
            0 => Self::Int,
            1 => Self::Uint,
            3 => Self::Int64,
            4 => Self::String,
            5 => Self::F32,
            6 => Self::F64,
            7 => Self::Vec3f,
            8 => Self::Vec3,
            9 => Self::Quaternion,
            10 => Self::Color4,
            11 => Self::List,
            12 => Self::Matrix,
            _ => return None,
        })
    }

    /// The kind's name in `enums/net_event_param_kind.yaml` (`int`, `vec3f`, `list`).
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Int => "int",
            Self::Uint => "uint",
            Self::Int64 => "int64",
            Self::String => "string",
            Self::F32 => "f32",
            Self::F64 => "f64",
            Self::Vec3f => "vec3f",
            Self::Vec3 => "vec3",
            Self::Quaternion => "quaternion",
            Self::Color4 => "color4",
            Self::List => "list",
            Self::Matrix => "matrix",
        }
    }
}

/// One parameter of a `NetEventParams` blob, by kind. `Debug` shows a number's value and of a
/// text only its length.
#[derive(Clone, PartialEq)]
pub enum Param {
    /// Kind 0: a signed integer, zigzag varint.
    Int(i64),
    /// Kind 1: an unsigned integer or a bool, varint.
    Uint(u64),
    /// Kind 3: a signed 64-bit integer, 8 bytes little-endian.
    Int64(i64),
    /// Kind 4: a string, varint length and bytes, as they travelled (not checked to be UTF-8). It
    /// may hold a player's name, so it is a [`Secret`], zeroed on drop and never shown.
    Text(Secret<Vec<u8>>),
    /// Kind 5: an `f32`, 4 bytes little-endian.
    F32(f32),
    /// Kind 6: an `f64`, 8 bytes little-endian.
    F64(f64),
    /// Kind 7: three `f32`, 12 bytes little-endian.
    Vec3f([f32; 3]),
    /// Kind 8: three zigzag varints.
    Vec3([i64; 3]),
    /// Kind 9: four `f32`, 16 bytes little-endian, a unit quaternion (OBSERVED in S1's
    /// `SetRotationLocal`; P1 does not know the kind).
    Quat([f32; 4]),
    /// Kind 10: four single bytes, a colour (INFERRED; the client's reader `FUN_1409210d0` and
    /// writer `FUN_1409215e0` are FACT, net-events.md). No capture shows one.
    Color4([u8; 4]),
    /// Kind 11: a list, `16`, the count as a tagged kind-1 parameter (`02 <n>`), then n tagged
    /// parameters of any kind (OBSERVED, s7-net-events section 3.1: `Deconstruct`'s `(list[int],
    /// list[int], i64)` and `DamageBlocks`' `(list[vec3])`).
    ///
    /// A list of pairs (`list[int,string]` and `list[int,int64]` in the signatures) counts its
    /// pairs, two parameters each, by the exe's writers (FACT, net-events.md); a blob does not say
    /// which a list is, so a list of pairs reads as its first half here, the rest as parameters
    /// after it. No capture shows one, and nothing reads the two client events that send one
    /// (`NotifyStartQuest`, `ReorderAndCleanUp`).
    List(Vec<Param>),
    /// Kind 12: a 3×3 matrix of nine `f32`, 36 bytes little-endian (the client's reader
    /// `FUN_140921340` and writer `FUN_1409217c0` are FACT, net-events.md). No capture shows one.
    Matrix([f32; 9]),
    /// A Result, with no kind in front: a zigzag code, a varint length and the text, as the
    /// message layer writes one (FACT, `OnTransferItemResponse`'s second parameter, net-events.md).
    /// Only [`parse_params_as`] reads one; the text is never shown.
    Result {
        /// The code.
        code: i64,
        /// The text, as it travelled.
        text: Secret<Vec<u8>>,
    },
}

impl fmt::Debug for Param {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Int(value) => write!(f, "Int({value})"),
            Self::Uint(value) => write!(f, "Uint({value})"),
            Self::Int64(value) => write!(f, "Int64({value})"),
            Self::Text(text) => write!(f, "Text(<{} bytes>)", text.len()),
            Self::F32(value) => write!(f, "F32({value})"),
            Self::F64(value) => write!(f, "F64({value})"),
            Self::Vec3f(value) => write!(f, "Vec3f({value:?})"),
            Self::Vec3(value) => write!(f, "Vec3({value:?})"),
            Self::Quat(value) => write!(f, "Quat({value:?})"),
            Self::Color4(value) => write!(f, "Color4({value:?})"),
            Self::List(values) => write!(f, "List(<{} entries>)", values.len()),
            Self::Matrix(value) => write!(f, "Matrix({value:?})"),
            Self::Result { code, text } => write!(f, "Result({code}, <{} bytes>)", text.len()),
        }
    }
}

impl Param {
    /// A text parameter (kind 4) of `bytes`.
    #[must_use]
    pub fn text(bytes: impl Into<Vec<u8>>) -> Self {
        Self::Text(Secret::new(bytes.into()))
    }

    /// The kind this parameter is written with; `None` for a Result, which has none.
    #[must_use]
    pub fn kind(&self) -> Option<Kind> {
        Some(match self {
            Self::Int(_) => Kind::Int,
            Self::Uint(_) => Kind::Uint,
            Self::Int64(_) => Kind::Int64,
            Self::Text(_) => Kind::String,
            Self::F32(_) => Kind::F32,
            Self::F64(_) => Kind::F64,
            Self::Vec3f(_) => Kind::Vec3f,
            Self::Vec3(_) => Kind::Vec3,
            Self::Quat(_) => Kind::Quaternion,
            Self::Color4(_) => Kind::Color4,
            Self::List(_) => Kind::List,
            Self::Matrix(_) => Kind::Matrix,
            Self::Result { .. } => return None,
        })
    }

    /// The kind's name ([`Kind::name`]), `result` for a Result; a list names the kinds of its
    /// entries (`list[int, int]`). For logs: never a value.
    #[must_use]
    pub fn kind_name(&self) -> String {
        match (self, self.kind()) {
            (Self::List(entries), _) => format!("list[{}]", kind_names(entries)),
            (_, Some(kind)) => kind.name().to_owned(),
            (_, None) => "result".to_owned(),
        }
    }

    /// The value as a signed integer, for the integer kinds (a `Uint` above `i64::MAX` is not).
    #[must_use]
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int(value) | Self::Int64(value) => Some(*value),
            Self::Uint(value) => i64::try_from(*value).ok(),
            _ => None,
        }
    }

    /// The bytes of a text. Keep the borrow short and never log them.
    #[must_use]
    pub fn as_text(&self) -> Option<&[u8]> {
        match self {
            Self::Text(text) => Some(text.expose()),
            _ => None,
        }
    }
}

/// Why a parameter blob does not read. Messages name positions and kinds, never values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ParamsError {
    /// A kind no known parameter uses: 2, 13 and up, or negative (msg §1.11, [`Kind`]).
    #[error("parameter {index} has kind {kind}, which no known parameter uses")]
    UnknownKind {
        /// The parameter's position.
        index: usize,
        /// The kind read.
        kind: i64,
    },
    /// The blob ends inside a parameter.
    #[error("parameter {index} is cut short")]
    Truncated {
        /// The parameter's position.
        index: usize,
    },
    /// More than [`MAX_PARAMS`] parameters, or more than [`MAX_PARAMS_IN_ALL`] counting those
    /// inside lists.
    #[error("more than {MAX_PARAMS} parameters, or {MAX_PARAMS_IN_ALL} counting those in lists")]
    TooMany,
    /// A list whose count is not a kind-1 parameter.
    #[error("parameter {index} is a list whose count is not an unsigned parameter")]
    ListCount {
        /// The parameter's position (the outermost list's, for a list inside a list).
        index: usize,
    },
    /// A list of more entries than the blob could hold.
    #[error("parameter {index} is a list of more entries than the blob holds")]
    ListTooLong {
        /// The parameter's position (the outermost list's, for a list inside a list).
        index: usize,
    },
    /// Lists nested deeper than [`MAX_LIST_DEPTH`].
    #[error("parameter {index} nests lists more than {MAX_LIST_DEPTH} deep")]
    ListTooDeep {
        /// The parameter's position (the outermost list's).
        index: usize,
    },
}

/// Reads a `NetEventParams` blob, every parameter by its kind. Never panics, whatever the input;
/// work and memory are bounded by the blob's size, [`MAX_PARAMS`], [`MAX_PARAMS_IN_ALL`] and
/// [`MAX_LIST_DEPTH`]. A kind-less Result cannot be told from the blob alone: read a blob that
/// may hold one with [`parse_params_as`].
///
/// # Errors
///
/// [`ParamsError`] for an unknown kind, a cut-short value, too many parameters, or a list that is
/// malformed, too long or nested too deep.
pub fn parse_params(blob: &[u8]) -> Result<Vec<Param>, ParamsError> {
    parse_params_as(blob, &[])
}

/// Reads a `NetEventParams` blob laid out as `signature`, one parameter list of a schema set's
/// `net_events::SIGNATURES` (a `handled` or a `sent` list): as [`parse_params`] does, except that a
/// parameter where the signature has a [`ParamKind::Result`] is read as the kind-less Result
/// ([`Param::Result`]). Every other parameter carries its kind and is read by it whatever the
/// signature has there, and so are the parameters past the signature's end: the signatures
/// describe events and are not for refusing one (some lists are partial). A signature without a
/// Result reads as [`parse_params`] does.
///
/// # Errors
///
/// As [`parse_params`]; a Result cut short is [`ParamsError::Truncated`].
pub fn parse_params_as(blob: &[u8], signature: &[ParamKind]) -> Result<Vec<Param>, ParamsError> {
    let mut reader = Reader::new(blob);
    let mut budget = MAX_PARAMS_IN_ALL;
    let mut params = Vec::new();
    while !reader.is_empty() {
        let index = params.len();
        if index >= MAX_PARAMS {
            return Err(ParamsError::TooMany);
        }
        let param = if signature.get(index) == Some(&ParamKind::Result) {
            read_result(&mut reader, index, &mut budget)?
        } else {
            read_param(&mut reader, index, 0, &mut budget)?
        };
        params.push(param);
    }
    Ok(params)
}

/// One tagged parameter. `index` is the top-level position errors name, `depth` the number of
/// lists around it, `budget` what is left of [`MAX_PARAMS_IN_ALL`].
fn read_param(
    reader: &mut Reader<'_>,
    index: usize,
    depth: usize,
    budget: &mut usize,
) -> Result<Param, ParamsError> {
    *budget = budget.checked_sub(1).ok_or(ParamsError::TooMany)?;
    let short = |_| ParamsError::Truncated { index };
    let number = reader.read_zigzag().map_err(short)?;
    let Some(kind) = Kind::from_number(number) else {
        return Err(ParamsError::UnknownKind {
            index,
            kind: number,
        });
    };
    let param = match kind {
        Kind::Int => Param::Int(reader.read_zigzag().map_err(short)?),
        Kind::Uint => Param::Uint(reader.read_varint().map_err(short)?),
        Kind::Int64 => Param::Int64(i64::from_le_bytes(fixed(reader, index)?)),
        Kind::String => Param::Text(read_text(reader, index)?),
        Kind::F32 => Param::F32(f32::from_le_bytes(fixed(reader, index)?)),
        Kind::F64 => Param::F64(f64::from_le_bytes(fixed(reader, index)?)),
        Kind::Vec3f => Param::Vec3f(floats(reader, index)?),
        Kind::Vec3 => Param::Vec3(vec3(reader, index)?),
        Kind::Quaternion => Param::Quat(floats(reader, index)?),
        Kind::Color4 => Param::Color4(fixed(reader, index)?),
        Kind::List => {
            if depth >= MAX_LIST_DEPTH {
                return Err(ParamsError::ListTooDeep { index });
            }
            // The count is itself a tagged parameter, of kind 1.
            if reader.read_zigzag().map_err(short)? != Kind::Uint.number() {
                return Err(ParamsError::ListCount { index });
            }
            let count = reader.read_varint().map_err(short)?;
            // Each entry takes at least two bytes (its kind and a byte of value), so a count the
            // rest cannot hold, or one beyond the budget, is refused before anything is allocated.
            let fits = reader.remaining() / 2;
            let count = usize::try_from(count)
                .ok()
                .filter(|&count| count <= fits && count <= *budget)
                .ok_or(ParamsError::ListTooLong { index })?;
            let mut entries = Vec::with_capacity(count);
            for _ in 0..count {
                entries.push(read_param(reader, index, depth + 1, budget)?);
            }
            Param::List(entries)
        }
        Kind::Matrix => Param::Matrix(floats(reader, index)?),
    };
    Ok(param)
}

/// A kind-less Result at top-level position `index`.
fn read_result(
    reader: &mut Reader<'_>,
    index: usize,
    budget: &mut usize,
) -> Result<Param, ParamsError> {
    *budget = budget.checked_sub(1).ok_or(ParamsError::TooMany)?;
    let code = reader
        .read_zigzag()
        .map_err(|_| ParamsError::Truncated { index })?;
    Ok(Param::Result {
        code,
        text: read_text(reader, index)?,
    })
}

/// A varint length and that many bytes.
fn read_text(reader: &mut Reader<'_>, index: usize) -> Result<Secret<Vec<u8>>, ParamsError> {
    let short = |_| ParamsError::Truncated { index };
    let len = reader.read_varint().map_err(short)?;
    let len = usize::try_from(len).map_err(|_| ParamsError::Truncated { index })?;
    Ok(Secret::new(reader.read_slice(len).map_err(short)?.to_vec()))
}

fn fixed<const N: usize>(reader: &mut Reader<'_>, index: usize) -> Result<[u8; N], ParamsError> {
    let bytes = reader
        .read_slice(N)
        .map_err(|_| ParamsError::Truncated { index })?;
    let mut out = [0u8; N];
    out.copy_from_slice(bytes);
    Ok(out)
}

fn floats<const N: usize>(reader: &mut Reader<'_>, index: usize) -> Result<[f32; N], ParamsError> {
    let mut out = [0f32; N];
    for value in &mut out {
        *value = f32::from_le_bytes(fixed(reader, index)?);
    }
    Ok(out)
}

fn vec3(reader: &mut Reader<'_>, index: usize) -> Result<[i64; 3], ParamsError> {
    let mut out = [0i64; 3];
    for value in &mut out {
        *value = reader
            .read_zigzag()
            .map_err(|_| ParamsError::Truncated { index })?;
    }
    Ok(out)
}

/// Writes a `NetEventParams` blob, the inverse of [`parse_params`] and, for a list holding a
/// Result, of [`parse_params_as`]. An empty list gives an empty blob, as P1's encoder writes it
/// (msg §1.11).
#[must_use]
pub fn encode_params(params: &[Param]) -> Vec<u8> {
    let mut out = Writer::with_capacity(4 * params.len());
    for param in params {
        write_param(&mut out, param);
    }
    out.into_vec()
}

fn write_param(out: &mut Writer, param: &Param) {
    if let Some(kind) = param.kind() {
        out.zigzag(kind.number());
    }
    match param {
        Param::Int(value) => {
            out.zigzag(*value);
        }
        Param::Uint(value) => {
            out.varint(*value);
        }
        Param::Int64(value) => {
            out.bytes(&value.to_le_bytes());
        }
        Param::Text(text) => {
            out.length_delimited(text.expose());
        }
        Param::F32(value) => {
            out.bytes(&value.to_le_bytes());
        }
        Param::F64(value) => {
            out.bytes(&value.to_le_bytes());
        }
        Param::Vec3f(values) => floats_into(out, values),
        Param::Vec3(values) => {
            for value in values {
                out.zigzag(*value);
            }
        }
        Param::Quat(values) => floats_into(out, values),
        Param::Color4(bytes) => {
            out.bytes(bytes);
        }
        Param::List(entries) => {
            // The count as a tagged kind-1 parameter, then the entries.
            let count = u64::try_from(entries.len()).unwrap_or(u64::MAX);
            write_param(out, &Param::Uint(count));
            for entry in entries {
                write_param(out, entry);
            }
        }
        Param::Matrix(values) => floats_into(out, values),
        Param::Result { code, text } => {
            out.zigzag(*code).length_delimited(text.expose());
        }
    }
}

fn floats_into(out: &mut Writer, values: &[f32]) {
    for value in values {
        out.bytes(&value.to_le_bytes());
    }
}

/// The kinds of `params` for a log line, comma-separated (`uint, int`, `list[int], int64`): never a
/// value, since parameters can hold player names.
#[must_use]
pub fn kind_names(params: &[Param]) -> String {
    params
        .iter()
        .map(Param::kind_name)
        .collect::<Vec<_>>()
        .join(", ")
}

/// The kinds of a `NetEventParams` blob for a log line: [`kind_names`], `none` for an empty blob,
/// or why the blob does not read (positions and kinds only).
#[must_use]
pub fn describe_kinds(blob: &[u8]) -> String {
    match parse_params(blob) {
        Ok(params) if params.is_empty() => "none".to_owned(),
        Ok(params) => kind_names(&params),
        Err(error) => format!("unreadable: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generated::{exe_103_457, p1_103_455};

    fn text(value: &[u8]) -> Param {
        Param::text(value)
    }

    #[test]
    fn kinds_are_both_sets_net_event_param_kinds() {
        // Every number the sets' enums could name, and some they cannot.
        for number in -16..=64i32 {
            let ours = Kind::from_number(i64::from(number));
            assert_eq!(
                ours.map(Kind::name),
                exe_103_457::enums::net_event_param_kind::name(number),
                "{number}"
            );
            // p1-103-455 names every kind but the two P1 did not know.
            match p1_103_455::enums::net_event_param_kind::name(number) {
                Some(name) => assert_eq!(ours.map(Kind::name), Some(name), "{number}"),
                None => assert!(
                    matches!(ours, None | Some(Kind::Color4 | Kind::Matrix)),
                    "{number}"
                ),
            }
        }
        for kind in Kind::ALL {
            assert_eq!(Kind::from_number(kind.number()), Some(kind));
        }
        use exe_103_457::enums::net_event_param_kind as set;
        assert_eq!(Kind::List.number(), i64::from(set::LIST));
        assert_eq!(Kind::Color4.number(), i64::from(set::COLOR4));
        assert_eq!(Kind::Matrix.number(), i64::from(set::MATRIX));
        assert_eq!(Kind::Quaternion.number(), i64::from(set::QUATERNION));
    }

    #[test]
    fn every_kind_round_trips() {
        let params = vec![
            Param::Int(-5),
            Param::Uint(1 << 40),
            Param::Int64(i64::MIN),
            text(b"a name"),
            Param::F32(1.5),
            Param::F64(-2.25),
            Param::Vec3f([1.0, -2.0, 3.5]),
            Param::Vec3([-1, 0, i64::MAX]),
            Param::Quat([0.0, 0.0, 0.0, 1.0]),
            Param::List(vec![Param::Vec3([1, 2, 3]), Param::Vec3([-4, -5, -6])]),
            Param::List(vec![
                Param::Int(1),
                Param::List(vec![text(b"x")]),
                Param::List(Vec::new()),
            ]),
            Param::Color4([0x10, 0x80, 0xff, 0x00]),
            Param::Matrix([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, -1.0]),
        ];
        let blob = encode_params(&params);
        assert_eq!(parse_params(&blob).unwrap(), params);
        assert!(parse_params(&[]).unwrap().is_empty(), "no parameters");
        assert!(encode_params(&[]).is_empty());
        // The kinds 10 and 12 of the 103-457 exe: first bytes 0x14 and 0x18, 4 and 36 bytes.
        let colour = encode_params(&[Param::Color4([1, 2, 3, 4])]);
        assert_eq!(colour, [0x14, 1, 2, 3, 4]);
        let matrix = encode_params(&[Param::Matrix([0.5; 9])]);
        assert_eq!((matrix[0], matrix.len()), (0x18, 37));
        assert_eq!(
            kind_names(&params[11..]),
            "color4, matrix",
            "the set's names"
        );
        // Text values never reach Debug output.
        assert_eq!(format!("{:?}", params[3]), "Text(<6 bytes>)");
        assert_eq!(format!("{:?}", params[9]), "List(<2 entries>)");
        assert!(!format!("{params:?}").contains("a name"));
        assert_eq!(params[3].as_text(), Some(&b"a name"[..]));
        assert_eq!(params[0].as_text(), None);
        assert_eq!(params[3].kind(), Some(Kind::String));
    }

    #[test]
    fn kind_11_is_a_list_of_tagged_parameters() {
        // s7-net-events section 3.1: Deconstruct is (list[int], list[int], i64 station),
        // `16 02 01 00 <slot> 16 02 01 00 <n> 06 <i64>`.
        let mut deconstruct = vec![0x16, 0x02, 0x01, 0x00, 0x0a, 0x16, 0x02, 0x01, 0x00, 0x06];
        deconstruct.push(0x06);
        deconstruct.extend(70_000i64.to_le_bytes());
        let params = parse_params(&deconstruct).unwrap();
        assert_eq!(
            params,
            [
                Param::List(vec![Param::Int(5)]),
                Param::List(vec![Param::Int(3)]),
                Param::Int64(70_000),
            ]
        );
        assert_eq!(encode_params(&params), deconstruct);
        assert_eq!(kind_names(&params), "list[int], list[int], int64");
        // DamageBlocks' payload is (list[vec3]), `16 02 01 10 <x y z>`: the `02 01` the vec3-array
        // reading could not explain is the count.
        let damage = [0x16, 0x02, 0x01, 0x10, 0x80, 0x01, 0xa0, 0x01, 0x81, 0x01];
        let params = parse_params(&damage).unwrap();
        assert_eq!(params, [Param::List(vec![Param::Vec3([64, 80, -65])])]);
        assert_eq!(encode_params(&params), damage);
        assert_eq!(describe_kinds(&damage), "list[vec3]");
        assert_eq!(describe_kinds(&[]), "none");
        // The kinds a log line shows, never the values.
        let event = encode_params(&[
            Param::Uint(2),
            Param::Int(12),
            text(b"Somebody"),
            Param::F64(1.5),
        ]);
        let described = describe_kinds(&event);
        assert_eq!(described, "uint, int, string, f64");
        assert!(!described.contains("Somebody"));
        assert_eq!(
            describe_kinds(&[0x04, 0x00]),
            "unreadable: parameter 0 has kind 2, which no known parameter uses"
        );
    }

    #[test]
    fn a_kindless_result_reads_where_the_signature_puts_it() {
        // OnTransferItemResponse as the client sends it: (int64, result), the Result a zigzag
        // code, a length and the text with no kind in front (net-events.md).
        let signature = exe_103_457::net_events::SIGNATURES
            .iter()
            .find(|event| event.name == "OnTransferItemResponse")
            .and_then(|event| event.sent.first().copied())
            .unwrap();
        assert_eq!(signature, [ParamKind::Int64, ParamKind::Result]);
        let params = vec![
            Param::Int64(-9),
            Param::Result {
                code: -3,
                text: Secret::new(b"not here".to_vec()),
            },
        ];
        let blob = encode_params(&params);
        let mut expected = vec![0x06];
        expected.extend((-9i64).to_le_bytes());
        expected.extend([0x05, 0x08]);
        expected.extend(b"not here");
        assert_eq!(blob, expected);
        assert_eq!(parse_params_as(&blob, signature).unwrap(), params);
        assert_eq!(kind_names(&params), "int64, result");
        assert_eq!(params[1].kind(), None);
        assert_eq!(format!("{:?}", params[1]), "Result(-3, <8 bytes>)");
        // Read by kinds alone, the Result's code is taken for a kind: here -3, refused.
        assert_eq!(
            parse_params(&blob),
            Err(ParamsError::UnknownKind { index: 1, kind: -3 })
        );
        // A Result with code 0 and no text, at the end; one cut short.
        let empty = [0x00, 0x00];
        assert_eq!(
            parse_params_as(&empty, &[ParamKind::Result]).unwrap(),
            [Param::Result {
                code: 0,
                text: Secret::default(),
            }]
        );
        assert_eq!(
            parse_params_as(&[0x00, 0x05, b'a'], &[ParamKind::Result]),
            Err(ParamsError::Truncated { index: 0 })
        );
        assert_eq!(
            parse_params_as(&[0x80], &[ParamKind::Result]),
            Err(ParamsError::Truncated { index: 0 })
        );
        // Other kinds are read by their own kind whatever the signature has, and past its end.
        let loose = encode_params(&[text(b"x"), Param::Int(1), Param::F32(2.0)]);
        assert_eq!(
            parse_params_as(&loose, &[ParamKind::Int64]),
            parse_params(&loose)
        );
    }

    #[test]
    fn a_signature_without_a_result_reads_as_the_kinds_do() {
        let signatures: [&[ParamKind]; 4] = [
            &[],
            &[ParamKind::Int, ParamKind::Uint],
            &[ParamKind::String, ParamKind::ListInt, ParamKind::Int64],
            &[ParamKind::Vec3f; 8],
        ];
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..2000 {
            let len = usize::try_from(next() % 24).unwrap();
            let blob: Vec<u8> = (0..len).map(|_| (next() >> 24) as u8).collect();
            for signature in signatures {
                assert_eq!(parse_params_as(&blob, signature), parse_params(&blob));
            }
        }
    }

    #[test]
    fn hostile_lists_are_refused_without_panicking() {
        // A count that is not a kind-1 parameter (P1's old reading: a bare varint).
        assert_eq!(
            parse_params(&[0x16, 0x01, 0x10, 0x00, 0x00, 0x00]),
            Err(ParamsError::ListCount { index: 0 })
        );
        // A count the blob cannot hold, at the top and inside a list.
        assert_eq!(
            parse_params(&[0x16, 0x02, 0xff, 0xff, 0xff, 0xff, 0x0f, 0, 0, 0]),
            Err(ParamsError::ListTooLong { index: 0 })
        );
        assert_eq!(
            parse_params(&[0x00, 0x00, 0x16, 0x02, 0x01, 0x16, 0x02, 0x05, 0x00, 0x00]),
            Err(ParamsError::ListTooLong { index: 1 })
        );
        // Nesting: MAX_LIST_DEPTH lists read, one more is refused.
        let nested = |depth: usize| {
            let mut param = Param::Int(1);
            for _ in 0..depth {
                param = Param::List(vec![param]);
            }
            encode_params(&[param])
        };
        assert!(parse_params(&nested(MAX_LIST_DEPTH)).is_ok());
        assert_eq!(
            parse_params(&nested(MAX_LIST_DEPTH + 1)),
            Err(ParamsError::ListTooDeep { index: 0 })
        );
        // Deep nesting in a long blob stops at the bound, without recursing further.
        let deep: Vec<u8> = [0x16, 0x02, 0x01].repeat(100_000);
        assert_eq!(
            parse_params(&deep),
            Err(ParamsError::ListTooDeep { index: 0 })
        );
        // The budget counts parameters inside lists: a list of MAX_PARAMS_IN_ALL entries is one
        // too many with the list itself.
        let fits = Param::List(vec![Param::Uint(0); MAX_PARAMS_IN_ALL - 1]);
        assert!(parse_params(&encode_params(&[fits])).is_ok());
        let over = Param::List(vec![Param::Uint(0); MAX_PARAMS_IN_ALL]);
        assert_eq!(
            parse_params(&encode_params(&[over])),
            Err(ParamsError::ListTooLong { index: 0 })
        );
        let spread = vec![Param::List(vec![Param::Uint(0); 100]); MAX_PARAMS];
        assert_eq!(
            parse_params(&encode_params(&spread)),
            Err(ParamsError::ListTooLong { index: 40 })
        );
        // A list cut short inside an entry.
        assert_eq!(
            parse_params(&[0x16, 0x02, 0x02, 0x00, 0x02, 0x06, 0x01]),
            Err(ParamsError::Truncated { index: 0 })
        );
    }

    #[test]
    fn hostile_blobs_are_refused_without_panicking() {
        // Kinds no parameter uses (2, 13, 63), negative kinds (odd first byte).
        for kind in [0x04u8, 0x1a, 0x7e, 0x01, 0x7f] {
            assert!(matches!(
                parse_params(&[kind, 0, 0, 0]),
                Err(ParamsError::UnknownKind { index: 0, .. })
            ));
        }
        // Kinds 10 and 12, which the 103-457 exe reads, are no longer unknown: four bytes and
        // thirty-six.
        assert_eq!(
            parse_params(&[0x14, 0, 0, 0]),
            Err(ParamsError::Truncated { index: 0 })
        );
        assert_eq!(
            parse_params(&[0x14, 9, 8, 7, 6]).unwrap(),
            [Param::Color4([9, 8, 7, 6])]
        );
        assert_eq!(
            parse_params(&[0x18; 36]),
            Err(ParamsError::Truncated { index: 0 })
        );
        // Cut short at every possible place: a cut between two parameters leaves the ones
        // before it, any other cut is a truncated parameter.
        let params = [Param::Int64(7), text(b"xyz"), Param::Vec3f([0.0; 3])];
        let blob = encode_params(&params);
        let boundaries = [9, 14];
        for len in 1..blob.len() {
            let result = parse_params(&blob[..len]);
            match boundaries.iter().position(|&end| end == len) {
                Some(index) => assert_eq!(result.unwrap(), params[..=index], "{len}"),
                None => assert!(
                    matches!(result, Err(ParamsError::Truncated { .. })),
                    "{len}: {result:?}"
                ),
            }
        }
        // A text length beyond the blob, a varint that never ends.
        assert!(parse_params(&[0x08, 0xff, 0xff, 0x01, b'a']).is_err());
        assert!(
            parse_params(&[
                0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01
            ])
            .is_err()
        );
        // A list count the blob cannot hold is refused before allocating.
        assert!(matches!(
            parse_params(&[0x16, 0x02, 0xff, 0xff, 0xff, 0xff, 0x0f, 0, 0, 0]),
            Err(ParamsError::ListTooLong { index: 0 })
        ));
        // Too many parameters.
        let many = encode_params(&vec![Param::Uint(0); MAX_PARAMS + 1]);
        assert_eq!(parse_params(&many), Err(ParamsError::TooMany));
        let enough = encode_params(&vec![Param::Uint(0); MAX_PARAMS]);
        assert_eq!(parse_params(&enough).unwrap().len(), MAX_PARAMS);
        let results = vec![ParamKind::Result; MAX_PARAMS + 1];
        let many = encode_params(&vec![
            Param::Result {
                code: 1,
                text: Secret::default(),
            };
            MAX_PARAMS + 1
        ]);
        assert_eq!(parse_params_as(&many, &results), Err(ParamsError::TooMany));
    }

    #[test]
    fn arbitrary_bytes_never_panic() {
        // A deterministic sweep over short blobs and a pseudo-random long one, read by kinds and
        // with a Result in every place.
        let results = [ParamKind::Result; 4];
        for a in 0..=255u8 {
            for b in [0u8, 1, 2, 0x16, 0x7f, 0x80, 0xff] {
                let _ = parse_params(&[a, b]);
                let _ = parse_params(&[a, b, a, b, 0x80]);
                let _ = parse_params_as(&[a, b, a, b, 0x80], &results);
            }
        }
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let noise: Vec<u8> = (0..4096)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 24) as u8
            })
            .collect();
        for start in 0..64 {
            let _ = parse_params(&noise[start..]);
            let _ = parse_params_as(&noise[start..], &results);
        }
    }
}

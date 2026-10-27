//! A Granny 2 file: its header, its sections (decompressed), the pointer fixups between them, and
//! a view of its objects through the type definitions the file carries
//! (docs/research/w13c-granny-swings.md section 1).
//!
//! Only the layout the install uses is read: the little-endian 32-bit magic, file format 7, the
//! header of `0x1C8` bytes with 8 section headers, compression 0 (stored) or 4 (BitKnit 2,
//! [`super::bitknit`]). A pointer is 4 bytes in the section data; its target comes from the
//! section's fixup table (12 bytes each: the offset in the section, then the target's section and
//! offset), and a pointer with no fixup is null. The mixed-marshalling tables only say which
//! objects to byte-swap on a big-endian reader and are not read.

use std::collections::BTreeMap;

use super::{GrannyError, Limits, bitknit};

/// The little-endian, 32-bit pointer magic (FACT, every `.gr2` and `.gsf` of the install; the
/// Granny 2.11 runtime in the exe).
pub const MAGIC_LE32: [u8; 16] = [
    0x29, 0xDE, 0x6C, 0xC0, 0xBA, 0xA4, 0x53, 0x2B, 0x25, 0xF5, 0xB7, 0xA5, 0xF6, 0x66, 0xE2, 0xEE,
];
/// The only file format version read.
pub const FORMAT_VERSION: u32 = 7;
/// Section header size, in bytes.
const SECTION_HEADER: usize = 44;
/// Where the section headers start: the magic block (0x20) plus the header (0x48).
const SECTION_TABLE: usize = 0x68;
/// Compression types read.
const STORED: u32 = 0;
const OODLE1: u32 = 2;
const BITKNIT2: u32 = 4;

/// A place in a section.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Ref {
    /// Section index.
    pub section: u32,
    /// Byte offset in it.
    pub offset: u32,
}

impl Ref {
    fn plus(self, bytes: u32) -> Result<Self, GrannyError> {
        Ok(Self {
            section: self.section,
            offset: self
                .offset
                .checked_add(bytes)
                .ok_or(GrannyError::Bounds("offset overflow"))?,
        })
    }
}

/// The kinds of member a Granny type definition has (FACT, the exe's type names
/// `granny_transform`, `granny_real32`... at `0x141233668`; numbers as libbg3 lists them).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// 1: an object of the member's type, in place.
    Inline,
    /// 2: a pointer to one object.
    Reference,
    /// 3: a count and a pointer to that many objects in a row.
    ReferenceToArray,
    /// 4: a count and a pointer to that many pointers.
    ArrayOfReferences,
    /// 5: a pointer to a type and a pointer to an object of it.
    VariantReference,
    /// 7: a pointer to a type, a count and a pointer to that many objects of it.
    ReferenceToVariantArray,
    /// 8: a pointer to a NUL-terminated string.
    String,
    /// 9: a transform (flags, position, orientation, scale-shear: 68 bytes).
    Transform,
    /// 10: an `f32`.
    Real32,
    /// 11 to 14: a byte.
    Byte,
    /// 15 to 18: a 16-bit integer.
    Short,
    /// 19 and 20: a 32-bit integer.
    Int32,
    /// 21: a half float.
    Real16,
    /// 22: a pointer that is always null.
    EmptyReference,
}

impl Kind {
    fn from_raw(raw: u32) -> Result<Option<Self>, GrannyError> {
        Ok(Some(match raw {
            0 => return Ok(None),
            1 => Self::Inline,
            2 => Self::Reference,
            3 => Self::ReferenceToArray,
            4 => Self::ArrayOfReferences,
            5 => Self::VariantReference,
            7 => Self::ReferenceToVariantArray,
            8 => Self::String,
            9 => Self::Transform,
            10 => Self::Real32,
            11..=14 => Self::Byte,
            15..=18 => Self::Short,
            19 | 20 => Self::Int32,
            21 => Self::Real16,
            22 => Self::EmptyReference,
            _ => return Err(GrannyError::Type("unknown member kind")),
        }))
    }
}

/// One member of a type definition (32 bytes in a 32-bit file: kind, name, type, array count,
/// three extra words, one reserved).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    /// What it is.
    pub kind: Kind,
    /// Its name.
    pub name: String,
    /// The type of what it holds or points to, for the kinds that have one.
    pub of: Option<Ref>,
    /// Array count; 0 for a single value.
    pub count: u32,
}

/// Size of a member definition in a 32-bit file.
const MEMBER_DEF: u32 = 32;

/// A parsed Granny file.
#[derive(Debug, Clone)]
pub struct GrannyFile {
    sections: Vec<Vec<u8>>,
    /// Every pointer that is not null: where it is, where it points.
    fixups: BTreeMap<Ref, Ref>,
    /// The root object's type.
    pub root_type: Ref,
    /// The root object.
    pub root: Ref,
    limits: Limits,
}

fn u32_at(data: &[u8], at: usize) -> Result<u32, GrannyError> {
    let bytes = data
        .get(
            at..at
                .checked_add(4)
                .ok_or(GrannyError::Bounds("offset overflow"))?,
        )
        .ok_or(GrannyError::Bounds("read past the end"))?;
    Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn usize_of(value: u32) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}

impl GrannyFile {
    /// Parses `data` with the default [`Limits`].
    ///
    /// # Errors
    ///
    /// [`GrannyError`] for any layout the module docs do not describe, a limit exceeded or a
    /// section that does not decompress.
    pub fn parse(data: &[u8]) -> Result<Self, GrannyError> {
        Self::parse_with(data, Limits::default())
    }

    /// Parses `data` under `limits`.
    ///
    /// # Errors
    ///
    /// As [`GrannyFile::parse`].
    pub fn parse_with(data: &[u8], limits: Limits) -> Result<Self, GrannyError> {
        if data.len() > limits.file_bytes {
            return Err(GrannyError::Limit("file size"));
        }
        if data.get(..16) != Some(&MAGIC_LE32[..]) {
            return Err(GrannyError::Header(
                "not a little-endian 32-bit Granny file",
            ));
        }
        let header_size = usize_of(u32_at(data, 0x10)?);
        let version = u32_at(data, 0x20)?;
        let file_size = usize_of(u32_at(data, 0x24)?);
        let table = usize_of(u32_at(data, 0x2C)?);
        let count = usize_of(u32_at(data, 0x30)?);
        if version != FORMAT_VERSION {
            return Err(GrannyError::Header("file format version is not 7"));
        }
        if file_size != data.len() {
            return Err(GrannyError::Header("file size does not match the header"));
        }
        if table + 0x20 != SECTION_TABLE
            || count == 0
            || count > limits.sections
            || SECTION_TABLE + count * SECTION_HEADER != header_size
            || header_size > data.len()
        {
            return Err(GrannyError::Header("unexpected section table"));
        }
        let root_type = Ref {
            section: u32_at(data, 0x34)?,
            offset: u32_at(data, 0x38)?,
        };
        let root = Ref {
            section: u32_at(data, 0x3C)?,
            offset: u32_at(data, 0x40)?,
        };
        let mut sections = Vec::with_capacity(count);
        let mut headers = Vec::with_capacity(count);
        let mut total = 0usize;
        for i in 0..count {
            let at = SECTION_TABLE + i * SECTION_HEADER;
            let field = |n: usize| u32_at(data, at + n * 4);
            let header = SectionHeader {
                compression: field(0)?,
                offset: usize_of(field(1)?),
                packed: usize_of(field(2)?),
                size: usize_of(field(3)?),
                first16: usize_of(field(5)?),
                first8: usize_of(field(6)?),
                fixups_at: usize_of(field(7)?),
                fixups: usize_of(field(8)?),
            };
            if header.size > limits.section_bytes {
                return Err(GrannyError::Limit("section size"));
            }
            total = total.saturating_add(header.size);
            if total > limits.total_bytes {
                return Err(GrannyError::Limit("total section size"));
            }
            if header.fixups > limits.fixups {
                return Err(GrannyError::Limit("fixup count"));
            }
            let packed = data
                .get(header.offset..header.offset.saturating_add(header.packed))
                .ok_or(GrannyError::Bounds("section data outside the file"))?;
            sections.push(header.unpack(packed)?);
            headers.push(header);
        }
        let mut fixups = BTreeMap::new();
        for (i, header) in headers.iter().enumerate() {
            let table = header.fixup_table(data)?;
            let section = u32::try_from(i).unwrap_or(u32::MAX);
            for entry in table.as_chunks::<12>().0 {
                let at = u32_at(entry, 0)?;
                let target = Ref {
                    section: u32_at(entry, 4)?,
                    offset: u32_at(entry, 8)?,
                };
                let target_len = sections
                    .get(usize_of(target.section))
                    .map(Vec::len)
                    .ok_or(GrannyError::Bounds("fixup to a missing section"))?;
                if usize_of(at).saturating_add(4) > sections[i].len()
                    || usize_of(target.offset) > target_len
                {
                    return Err(GrannyError::Bounds("fixup outside its section"));
                }
                fixups.insert(
                    Ref {
                        section,
                        offset: at,
                    },
                    target,
                );
            }
        }
        Ok(Self {
            sections,
            fixups,
            root_type,
            root,
            limits,
        })
    }

    /// The limits it was parsed under.
    #[must_use]
    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// `len` bytes at `at`.
    ///
    /// # Errors
    ///
    /// [`GrannyError::Bounds`] when they are not all in the section.
    pub fn bytes(&self, at: Ref, len: u32) -> Result<&[u8], GrannyError> {
        let section = self
            .sections
            .get(usize_of(at.section))
            .ok_or(GrannyError::Bounds("missing section"))?;
        let start = usize_of(at.offset);
        section
            .get(start..start.saturating_add(usize_of(len)))
            .ok_or(GrannyError::Bounds("read past a section"))
    }

    /// The `u32` at `at`.
    ///
    /// # Errors
    ///
    /// [`GrannyError::Bounds`].
    pub fn u32(&self, at: Ref) -> Result<u32, GrannyError> {
        u32_at(self.bytes(at, 4)?, 0)
    }

    /// The `f32` at `at`.
    ///
    /// # Errors
    ///
    /// [`GrannyError::Bounds`].
    pub fn f32(&self, at: Ref) -> Result<f32, GrannyError> {
        self.u32(at).map(f32::from_bits)
    }

    /// The pointer stored at `at`: its fixup's target, `None` for null.
    ///
    /// # Errors
    ///
    /// [`GrannyError::Bounds`] when `at` is outside its section, or a pointer without a fixup
    /// is not zero.
    pub fn pointer(&self, at: Ref) -> Result<Option<Ref>, GrannyError> {
        let raw = self.u32(at)?;
        match self.fixups.get(&at) {
            Some(target) => Ok(Some(*target)),
            None if raw == 0 => Ok(None),
            None => Err(GrannyError::Bounds("a pointer without a fixup")),
        }
    }

    /// The NUL-terminated string at `at`, at most 1 KiB, ASCII or UTF-8.
    ///
    /// # Errors
    ///
    /// [`GrannyError::Bounds`] or [`GrannyError::Type`] for an unterminated or invalid string.
    pub fn string(&self, at: Ref) -> Result<&str, GrannyError> {
        let section = self
            .sections
            .get(usize_of(at.section))
            .ok_or(GrannyError::Bounds("missing section"))?;
        let rest = section
            .get(usize_of(at.offset)..)
            .ok_or(GrannyError::Bounds("string outside its section"))?;
        let rest = &rest[..rest.len().min(1024)];
        let end = rest
            .iter()
            .position(|&b| b == 0)
            .ok_or(GrannyError::Type("unterminated string"))?;
        std::str::from_utf8(&rest[..end]).map_err(|_| GrannyError::Type("string is not UTF-8"))
    }

    /// The members of the type definition at `ty`.
    ///
    /// # Errors
    ///
    /// [`GrannyError`] for an unknown kind, a bad name or more members than the limit.
    pub fn members(&self, ty: Ref) -> Result<Vec<Member>, GrannyError> {
        let mut members = Vec::new();
        for i in 0..=self.limits.members {
            let at = ty.plus(
                u32::try_from(i)
                    .unwrap_or(u32::MAX)
                    .saturating_mul(MEMBER_DEF),
            )?;
            let Some(kind) = Kind::from_raw(self.u32(at)?)? else {
                return Ok(members);
            };
            let name = match self.pointer(at.plus(4)?)? {
                Some(name) => self.string(name)?.to_owned(),
                None => String::new(),
            };
            let of = self.pointer(at.plus(8)?)?;
            let count = self.u32(at.plus(12)?)?;
            if count > self.limits.array {
                return Err(GrannyError::Limit("member array count"));
            }
            members.push(Member {
                kind,
                name,
                of,
                count,
            });
        }
        Err(GrannyError::Limit("members in a type"))
    }

    /// The size in bytes of an object of the type at `ty`.
    ///
    /// # Errors
    ///
    /// As [`GrannyFile::members`], or [`GrannyError::Limit`] past the depth limit.
    pub fn type_size(&self, ty: Ref) -> Result<u32, GrannyError> {
        self.type_size_at(ty, 0)
    }

    fn type_size_at(&self, ty: Ref, depth: usize) -> Result<u32, GrannyError> {
        if depth > self.limits.depth {
            return Err(GrannyError::Limit("type nesting depth"));
        }
        let mut size = 0u32;
        for member in self.members(ty)? {
            size = size
                .checked_add(self.member_size(&member, depth)?)
                .ok_or(GrannyError::Limit("type size"))?;
        }
        Ok(size)
    }

    /// The bytes a member takes in its object.
    fn member_size(&self, member: &Member, depth: usize) -> Result<u32, GrannyError> {
        let one = match member.kind {
            Kind::Inline => {
                let of = member
                    .of
                    .ok_or(GrannyError::Type("inline member without a type"))?;
                self.type_size_at(of, depth + 1)?
            }
            Kind::Reference | Kind::String | Kind::Real32 | Kind::Int32 | Kind::EmptyReference => 4,
            Kind::ReferenceToArray | Kind::ArrayOfReferences | Kind::VariantReference => 8,
            Kind::ReferenceToVariantArray => 12,
            Kind::Transform => 68,
            Kind::Byte => 1,
            Kind::Short | Kind::Real16 => 2,
        };
        one.checked_mul(member.count.max(1))
            .ok_or(GrannyError::Limit("member size"))
    }

    /// The object of type `ty` at `at`.
    #[must_use]
    pub fn object(&self, ty: Ref, at: Ref) -> Object<'_> {
        Object { file: self, ty, at }
    }

    /// The root object.
    #[must_use]
    pub fn root_object(&self) -> Object<'_> {
        self.object(self.root_type, self.root)
    }
}

/// One section's header, as read.
struct SectionHeader {
    compression: u32,
    offset: usize,
    packed: usize,
    size: usize,
    first16: usize,
    first8: usize,
    fixups_at: usize,
    fixups: usize,
}

impl SectionHeader {
    fn unpack(&self, packed: &[u8]) -> Result<Vec<u8>, GrannyError> {
        if self.size == 0 {
            return if packed.is_empty() {
                Ok(Vec::new())
            } else {
                Err(GrannyError::Header("an empty section with data"))
            };
        }
        match self.compression {
            STORED => {
                if self.packed != self.size {
                    return Err(GrannyError::Header("stored section with two sizes"));
                }
                Ok(packed.to_vec())
            }
            BITKNIT2 => {
                // One stream for the whole section, as the exe's incremental file decompression
                // reads it (FUN_1400d0ec0, FUN_1400d16a0; OBSERVED, every BitKnit file).
                Ok(bitknit::decode(packed, self.size, 0)?.0)
            }
            OODLE1 => super::oodle1::decode(packed, self.first16, self.first8, self.size),
            _ => Err(GrannyError::Header("unsupported section compression")),
        }
    }

    /// The fixup table's bytes: stored as they are, or for a BitKnit section a `u32` length and
    /// one BitKnit stream (OBSERVED, libbg3's reader and the install; an Oodle 1 section's table
    /// is stored, OBSERVED: its length fills the gap to the next table).
    fn fixup_table(&self, data: &[u8]) -> Result<Vec<u8>, GrannyError> {
        let len = self
            .fixups
            .checked_mul(12)
            .ok_or(GrannyError::Limit("fixup count"))?;
        if len == 0 {
            return Ok(Vec::new());
        }
        match self.compression {
            BITKNIT2 => {
                let packed = usize_of(u32_at(data, self.fixups_at)?);
                let start = self.fixups_at + 4;
                let stream = data
                    .get(start..start.saturating_add(packed))
                    .ok_or(GrannyError::Bounds("fixups outside the file"))?;
                Ok(bitknit::decode(stream, len, 0)?.0)
            }
            _ => data
                .get(self.fixups_at..self.fixups_at.saturating_add(len))
                .map(<[u8]>::to_vec)
                .ok_or(GrannyError::Bounds("fixups outside the file")),
        }
    }
}

/// An object seen through its type definition.
#[derive(Debug, Clone, Copy)]
pub struct Object<'a> {
    file: &'a GrannyFile,
    /// Its type.
    pub ty: Ref,
    /// Where it is.
    pub at: Ref,
}

/// A member of an object, and where its value is.
#[derive(Debug, Clone)]
pub struct Field<'a> {
    file: &'a GrannyFile,
    /// Its definition.
    pub member: Member,
    /// Where its value is.
    pub at: Ref,
}

impl<'a> Object<'a> {
    /// The file it is in.
    #[must_use]
    pub fn file(&self) -> &'a GrannyFile {
        self.file
    }

    /// Every member with where its value lies.
    ///
    /// # Errors
    ///
    /// As [`GrannyFile::members`] and [`GrannyFile::type_size`].
    pub fn fields(&self) -> Result<Vec<Field<'a>>, GrannyError> {
        let mut at = self.at;
        let mut fields = Vec::new();
        for member in self.file.members(self.ty)? {
            let size = self.file.member_size(&member, 0)?;
            let next = at.plus(size)?;
            fields.push(Field {
                file: self.file,
                member,
                at,
            });
            at = next;
        }
        Ok(fields)
    }

    /// The member named `name`, if the type has one.
    ///
    /// # Errors
    ///
    /// As [`Object::fields`].
    pub fn field(&self, name: &str) -> Result<Option<Field<'a>>, GrannyError> {
        Ok(self.fields()?.into_iter().find(|f| f.member.name == name))
    }

    /// The member named `name`, which must exist with the kind `kind`.
    ///
    /// # Errors
    ///
    /// [`GrannyError::Missing`] when it does not.
    pub fn expect(&self, name: &'static str, kind: Kind) -> Result<Field<'a>, GrannyError> {
        self.field(name)?
            .filter(|f| f.member.kind == kind)
            .ok_or(GrannyError::Missing(name))
    }

    /// The string member `name`, empty when null.
    ///
    /// # Errors
    ///
    /// As [`Object::expect`].
    pub fn string(&self, name: &'static str) -> Result<&'a str, GrannyError> {
        self.expect(name, Kind::String)?.as_string()
    }

    /// The `f32` member `name`.
    ///
    /// # Errors
    ///
    /// As [`Object::expect`].
    pub fn real(&self, name: &'static str) -> Result<f32, GrannyError> {
        self.file.f32(self.expect(name, Kind::Real32)?.at)
    }

    /// The 32-bit integer member `name`.
    ///
    /// # Errors
    ///
    /// As [`Object::expect`].
    pub fn int(&self, name: &'static str) -> Result<i32, GrannyError> {
        let raw = self.file.u32(self.expect(name, Kind::Int32)?.at)?;
        Ok(i32::from_le_bytes(raw.to_le_bytes()))
    }
}

impl<'a> Field<'a> {
    /// A string member's text, empty when null.
    ///
    /// # Errors
    ///
    /// [`GrannyError`] for a bad pointer or string.
    pub fn as_string(&self) -> Result<&'a str, GrannyError> {
        match self.file.pointer(self.at)? {
            Some(at) => self.file.string(at),
            None => Ok(""),
        }
    }

    /// An inline member's object.
    ///
    /// # Errors
    ///
    /// [`GrannyError::Type`] when it is not inline.
    pub fn as_inline(&self) -> Result<Object<'a>, GrannyError> {
        match (self.member.kind, self.member.of) {
            (Kind::Inline, Some(ty)) => Ok(self.file.object(ty, self.at)),
            _ => Err(GrannyError::Type("not an inline member")),
        }
    }

    /// A reference member's object, `None` when null.
    ///
    /// # Errors
    ///
    /// [`GrannyError::Type`] when it is not a reference with a type.
    pub fn as_reference(&self) -> Result<Option<Object<'a>>, GrannyError> {
        let (Kind::Reference, Some(ty)) = (self.member.kind, self.member.of) else {
            return Err(GrannyError::Type("not a reference member"));
        };
        Ok(self
            .file
            .pointer(self.at)?
            .map(|at| self.file.object(ty, at)))
    }

    /// A variant reference's object, of the type it names; `None` when either is null.
    ///
    /// # Errors
    ///
    /// [`GrannyError::Type`] when it is not a variant reference.
    pub fn as_variant(&self) -> Result<Option<Object<'a>>, GrannyError> {
        if self.member.kind != Kind::VariantReference {
            return Err(GrannyError::Type("not a variant reference"));
        }
        let ty = self.file.pointer(self.at)?;
        let at = self.file.pointer(self.at.plus(4)?)?;
        Ok(ty.zip(at).map(|(ty, at)| self.file.object(ty, at)))
    }

    /// The objects of a reference-to-array member (in a row) or an array-of-references member
    /// (each through its pointer; null ones left out).
    ///
    /// # Errors
    ///
    /// [`GrannyError`] for another kind, a count above the limit or a bad pointer.
    pub fn as_array(&self) -> Result<Vec<Object<'a>>, GrannyError> {
        let ty = self
            .member
            .of
            .ok_or(GrannyError::Type("array member without a type"))?;
        let count = self.file.u32(self.at)?;
        if count > self.file.limits.array {
            return Err(GrannyError::Limit("array count"));
        }
        let Some(base) = self.file.pointer(self.at.plus(4)?)? else {
            return Ok(Vec::new());
        };
        let mut items = Vec::new();
        match self.member.kind {
            Kind::ReferenceToArray => {
                let stride = self.file.type_size(ty)?;
                // The whole array must lie in its section.
                if count > 0 {
                    self.file.bytes(
                        base,
                        stride
                            .checked_mul(count)
                            .ok_or(GrannyError::Limit("array size"))?,
                    )?;
                }
                for i in 0..count {
                    let at = base.plus(
                        stride
                            .checked_mul(i)
                            .ok_or(GrannyError::Limit("array size"))?,
                    )?;
                    items.push(self.file.object(ty, at));
                }
            }
            Kind::ArrayOfReferences => {
                for i in 0..count {
                    if let Some(at) = self.file.pointer(base.plus(i.saturating_mul(4))?)? {
                        items.push(self.file.object(ty, at));
                    }
                }
            }
            _ => return Err(GrannyError::Type("not an array member")),
        }
        Ok(items)
    }

    /// The `f32`s of a reference-to-array member whose type is one real (curve knots and
    /// controls).
    ///
    /// # Errors
    ///
    /// As [`Field::as_scalars`].
    pub fn as_reals(&self) -> Result<Vec<f32>, GrannyError> {
        Ok(self
            .as_scalars(4)?
            .into_iter()
            .map(f32::from_bits)
            .collect())
    }

    /// The raw values (`width` bytes each, little endian) of a reference-to-array member of
    /// scalars.
    ///
    /// # Errors
    ///
    /// [`GrannyError`] for another kind or width, a count above the limit or a bad pointer.
    pub fn as_scalars(&self, width: u32) -> Result<Vec<u32>, GrannyError> {
        if self.member.kind != Kind::ReferenceToArray {
            return Err(GrannyError::Type("not a reference to an array"));
        }
        let ty = self
            .member
            .of
            .ok_or(GrannyError::Type("array member without a type"))?;
        if self.file.type_size(ty)? != width {
            return Err(GrannyError::Type("array element of another width"));
        }
        let count = self.file.u32(self.at)?;
        if count > self.file.limits.array {
            return Err(GrannyError::Limit("array count"));
        }
        let Some(base) = self.file.pointer(self.at.plus(4)?)? else {
            return if count == 0 {
                Ok(Vec::new())
            } else {
                Err(GrannyError::Bounds("array without data"))
            };
        };
        let bytes = self.file.bytes(base, count.saturating_mul(width))?;
        Ok(bytes
            .chunks_exact(usize_of(width))
            .map(|c| match *c {
                [a] => u32::from(a),
                [a, b] => u32::from(u16::from_le_bytes([a, b])),
                [a, b, c, d] => u32::from_le_bytes([a, b, c, d]),
                _ => 0,
            })
            .collect())
    }

    /// A transform member's value.
    ///
    /// # Errors
    ///
    /// [`GrannyError::Type`] when it is not a transform.
    pub fn as_transform(&self) -> Result<super::Transform, GrannyError> {
        if self.member.kind != Kind::Transform {
            return Err(GrannyError::Type("not a transform"));
        }
        let bytes = self.file.bytes(self.at, 68)?;
        let f = |i: usize| {
            f32::from_le_bytes([
                bytes[i * 4],
                bytes[i * 4 + 1],
                bytes[i * 4 + 2],
                bytes[i * 4 + 3],
            ])
        };
        let flags = u32_at(bytes, 0)?;
        let mut scale_shear = [[0.0f32; 3]; 3];
        for (r, row) in scale_shear.iter_mut().enumerate() {
            for (c, v) in row.iter_mut().enumerate() {
                *v = f(8 + r * 3 + c);
            }
        }
        Ok(super::Transform {
            flags,
            position: [f(1), f(2), f(3)],
            orientation: [f(4), f(5), f(6), f(7)],
            scale_shear,
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Builds a file of stored sections: `sections[i]` (data, fixups as (offset, section,
    /// offset)), root type and root object.
    /// A section's data and its fixups (offset, target section, target offset).
    pub(crate) type Section = (Vec<u8>, Vec<(u32, u32, u32)>);

    pub(crate) fn build(sections: &[Section], root_type: Ref, root: Ref) -> Vec<u8> {
        let count = sections.len();
        let header = SECTION_TABLE + count * SECTION_HEADER;
        let mut out = vec![0u8; header];
        out[..16].copy_from_slice(&MAGIC_LE32);
        let put = |out: &mut Vec<u8>, at: usize, v: u32| {
            out[at..at + 4].copy_from_slice(&v.to_le_bytes());
        };
        put(&mut out, 0x10, u32::try_from(header).unwrap());
        put(&mut out, 0x20, FORMAT_VERSION);
        put(&mut out, 0x2C, 0x48);
        put(&mut out, 0x30, u32::try_from(count).unwrap());
        put(&mut out, 0x34, root_type.section);
        put(&mut out, 0x38, root_type.offset);
        put(&mut out, 0x3C, root.section);
        put(&mut out, 0x40, root.offset);
        for (i, (data, fixups)) in sections.iter().enumerate() {
            let at = SECTION_TABLE + i * SECTION_HEADER;
            let offset = u32::try_from(out.len()).unwrap();
            let len = u32::try_from(data.len()).unwrap();
            out.extend_from_slice(data);
            let fixups_at = u32::try_from(out.len()).unwrap();
            for (a, s, o) in fixups {
                for v in [a, s, o] {
                    out.extend_from_slice(&v.to_le_bytes());
                }
            }
            for (n, v) in [0, offset, len, len, 4, len, len, fixups_at]
                .into_iter()
                .chain([u32::try_from(fixups.len()).unwrap(), 0, 0])
                .enumerate()
            {
                put(&mut out, at + n * 4, v);
            }
        }
        let size = u32::try_from(out.len()).unwrap();
        put(&mut out, 0x24, size);
        out
    }

    #[test]
    fn rejects_what_it_does_not_know() {
        assert!(matches!(
            GrannyFile::parse(b"short"),
            Err(GrannyError::Header(_))
        ));
        let ok = build(&[(vec![0; 8], vec![])], Ref::default(), Ref::default());
        assert!(GrannyFile::parse(&ok).is_ok());
        let mut bad = ok.clone();
        bad[0x20] = 6;
        assert!(GrannyFile::parse(&bad).is_err());
        let mut bad = ok.clone();
        bad.push(0);
        assert!(GrannyFile::parse(&bad).is_err());
        let mut bad = ok.clone();
        // Compression 1 (Oodle 0).
        bad[SECTION_TABLE] = 1;
        assert!(GrannyFile::parse(&bad).is_err());
        // A fixup past its section.
        let bad = build(
            &[(vec![0; 8], vec![(6, 0, 0)])],
            Ref::default(),
            Ref::default(),
        );
        assert!(GrannyFile::parse(&bad).is_err());
        // Every truncation fails cleanly.
        for len in 0..ok.len() {
            assert!(GrannyFile::parse(&ok[..len]).is_err());
        }
        let limits = Limits {
            section_bytes: 4,
            ..Limits::default()
        };
        assert!(matches!(
            GrannyFile::parse_with(&ok, limits),
            Err(GrannyError::Limit(_))
        ));
    }
}

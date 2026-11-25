//! Marked parts of typed blobs.
//!
//! A blob layout in `blobs.yaml` may mark parts of itself (`marks`, [`libretrv_schema::BlobMark`]): an entity's
//! name inside `ReflectionBody`, say. [`marked_parts`] finds them in one blob value, after the blob's
//! transform (a zlib blob is inflated first), so that the decoder can seal them and the redactor can learn
//! and overwrite them. [`MarkedParts::overwritten`] gives the blob back with every part overwritten in place
//! (same length, `x` for personal and `A` for secret parts) and transformed again.
//!
//! A blob whose layout marks parts but in which they cannot be found (a stream that does not inflate, an
//! entity laid out otherwise) is an error: the caller cannot tell what it holds, so the decoder seals it
//! whole and the redactor drops it.
//!
//! The entity layout ([`BlobPart::EntityName`], OBSERVED in S1, docs/research/s1-gameplay-messages.md
//! section 12.2): `[kind u8][zigzag uleb id][uleb length][component*]`, a component being
//! `[uleb type][uleb body length][body]`. The first component has type 0. Its body is an object in the
//! binfab grammar of docs/research/p4-content-formats.md section 4.5, written as END-terminated sections; the
//! second section holds the name as field 2, a string. Only the scalar tokens and scalar fixed arrays that
//! S1 shows before the name are read; anything else stops the search.

use std::fmt;
use std::ops::Range;

use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress, Status};
use libretrv_schema::{BlobPart, BlobTransform, SchemaSet, Sensitivity};
use zeroize::Zeroizing;

use crate::wire::Reader;

/// Most bytes a compressed blob is inflated to when its marked parts are looked for (the frame layer's
/// limit for one frame).
pub const MAX_BLOB_INFLATED: usize = 64 << 20;

/// Why the marked parts of a blob could not be found. It names offsets and sizes only.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BlobError {
    /// A blob codec of the chain is missing from the schema set.
    #[error("blob codec {0} is not in the schema set")]
    UnknownCodec(String),
    /// The zlib stream does not inflate.
    #[error("the zlib stream does not inflate (stops after {consumed} of {len} byte(s))")]
    Inflate {
        /// Compressed bytes taken before it failed.
        consumed: usize,
        /// Compressed bytes in all.
        len: usize,
    },
    /// The zlib stream inflates to more than [`MAX_BLOB_INFLATED`] bytes.
    #[error("the zlib stream inflates to more than {MAX_BLOB_INFLATED} bytes")]
    TooLarge,
    /// The part is not where the layout puts it.
    #[error("part {part} not found: {why}")]
    NotFound {
        /// Which part.
        part: BlobPart,
        /// What did not fit (offsets and sizes only).
        why: String,
    },
    /// The overwritten bytes could not be compressed again.
    #[error("the overwritten bytes do not compress")]
    Deflate,
}

/// One transform undone to reach the marked layout, kept to redo it.
struct Layer {
    transform: BlobTransform,
    /// Whether the stream ended with a final block (otherwise it was sync-flushed and never finished).
    finished: bool,
    /// Bytes after a finished stream, kept as they are.
    tail: Vec<u8>,
}

/// The marked parts of one blob value.
pub struct MarkedParts {
    /// The bytes the parts lie in: the blob itself, or what its transforms give.
    data: Zeroizing<Vec<u8>>,
    /// The transforms undone, outermost first.
    layers: Vec<Layer>,
    /// Each part, its mark and its byte range in `data`.
    parts: Vec<(BlobPart, Sensitivity, Range<usize>)>,
}

impl fmt::Debug for MarkedParts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MarkedParts")
            .field("data_len", &self.data.len())
            .field("layers", &self.layers.len())
            .field(
                "parts",
                &self
                    .parts
                    .iter()
                    .map(|(part, class, range)| (part.as_str(), *class, range.len()))
                    .collect::<Vec<_>>(),
            )
            .finish()
    }
}

impl MarkedParts {
    /// The parts found: which, their mark and their bytes.
    pub fn parts(&self) -> impl Iterator<Item = (BlobPart, Sensitivity, &[u8])> {
        self.parts.iter().map(|(part, class, range)| {
            (
                *part,
                *class,
                self.data.get(range.clone()).unwrap_or_default(),
            )
        })
    }

    /// Number of parts found that are not empty.
    pub fn non_empty(&self) -> usize {
        self.parts.iter().filter(|(_, _, r)| !r.is_empty()).count()
    }

    /// Whether every part already consists of its fill byte (an earlier redaction overwrote it), so that
    /// [`MarkedParts::overwritten`] would change nothing but the compressed bytes.
    pub fn is_overwritten(&self) -> bool {
        self.parts.iter().all(|(_, class, range)| {
            let fill = fill_byte(*class);
            self.data
                .get(range.clone())
                .is_some_and(|part| part.iter().all(|b| *b == fill))
        })
    }

    /// The blob with every part overwritten in place with the same length (`x` for personal parts, `A` for
    /// secret ones) and its transforms redone. A recompressed stream differs from the original in its
    /// compressed bytes; a stream that was never finished is again sync-flushed and left open.
    ///
    /// # Errors
    ///
    /// [`BlobError::Deflate`] when a stream cannot be compressed again.
    pub fn overwritten(&self) -> Result<Vec<u8>, BlobError> {
        let mut data = Zeroizing::new(self.data.to_vec());
        for (_, class, range) in &self.parts {
            if let Some(region) = data.get_mut(range.clone()) {
                region.fill(fill_byte(*class));
            }
        }
        let mut bytes = data.to_vec();
        for layer in self.layers.iter().rev() {
            match layer.transform {
                BlobTransform::Zlib => {
                    let mut compressed =
                        deflate(&bytes, layer.finished).ok_or(BlobError::Deflate)?;
                    compressed.extend_from_slice(&layer.tail);
                    bytes = compressed;
                }
            }
        }
        Ok(bytes)
    }
}

/// The byte a part with mark `class` is overwritten with.
fn fill_byte(class: Sensitivity) -> u8 {
    if class == Sensitivity::Secret {
        b'A'
    } else {
        b'x'
    }
}

/// The marked parts of `bytes`, a value of blob codec `codec`: `Ok(None)` when the codec (or the layout it
/// wraps) marks nothing.
///
/// # Errors
///
/// A [`BlobError`] when the layout marks parts that cannot be found in `bytes`.
pub fn marked_parts(
    schema: &SchemaSet,
    codec: &str,
    bytes: &[u8],
) -> Result<Option<MarkedParts>, BlobError> {
    let marks = schema.blob_marks(codec);
    if marks.is_empty() {
        return Ok(None);
    }
    let mut data = Zeroizing::new(bytes.to_vec());
    let mut layers = Vec::new();
    let mut current = schema
        .blob(codec)
        .ok_or_else(|| BlobError::UnknownCodec(codec.to_owned()))?;
    // `blob_marks` found marks within as many steps as there are codecs, so this ends.
    while let (Some(transform), Some(inner)) = (current.transform, current.wraps.as_deref()) {
        match transform {
            BlobTransform::Zlib => {
                let (inflated, finished, consumed) = inflate(&data)?;
                layers.push(Layer {
                    transform,
                    finished,
                    tail: data.get(consumed..).unwrap_or_default().to_vec(),
                });
                data = inflated;
            }
        }
        current = schema
            .blob(inner)
            .ok_or_else(|| BlobError::UnknownCodec(inner.to_owned()))?;
    }
    let mut parts = Vec::new();
    for mark in marks {
        let range = match mark.part {
            BlobPart::EntityName => entity_name(&data)?,
        };
        parts.push((mark.part, mark.sensitive, range));
    }
    Ok(Some(MarkedParts {
        data,
        layers,
        parts,
    }))
}

/// Inflates a zlib stream: what it gives, whether it ended with a final block, and the compressed bytes it
/// took. A stream without a final block must take every byte (a sync-flushed stream left open).
fn inflate(input: &[u8]) -> Result<(Zeroizing<Vec<u8>>, bool, usize), BlobError> {
    let mut inflater = Decompress::new(true);
    let mut out = Zeroizing::new(Vec::new());
    let failed = |inflater: &Decompress| BlobError::Inflate {
        consumed: usize::try_from(inflater.total_in()).unwrap_or(usize::MAX),
        len: input.len(),
    };
    loop {
        if out.len() >= MAX_BLOB_INFLATED {
            return Err(BlobError::TooLarge);
        }
        let room = (MAX_BLOB_INFLATED - out.len()).min(64 << 10);
        out.reserve_exact(room);
        let (in_before, out_before) = (inflater.total_in(), inflater.total_out());
        let rest = usize::try_from(in_before)
            .ok()
            .and_then(|at| input.get(at..))
            .ok_or_else(|| failed(&inflater))?;
        let status = inflater
            .decompress_vec(rest, &mut out, FlushDecompress::None)
            .map_err(|_| failed(&inflater))?;
        let consumed = usize::try_from(inflater.total_in()).map_err(|_| failed(&inflater))?;
        if status == Status::StreamEnd {
            return Ok((out, true, consumed));
        }
        if inflater.total_in() == in_before && inflater.total_out() == out_before {
            return if consumed == input.len() && !out.is_empty() {
                Ok((out, false, consumed))
            } else {
                Err(failed(&inflater))
            };
        }
    }
}

/// `data` compressed as one zlib stream, finished with a final block when `finish`, otherwise ending in a
/// sync flush.
fn deflate(data: &[u8], finish: bool) -> Option<Vec<u8>> {
    let mut z = Compress::new(Compression::default(), true);
    let flush = if finish {
        FlushCompress::Finish
    } else {
        FlushCompress::Sync
    };
    let mut out = Vec::new();
    loop {
        out.reserve(data.len() / 4 + 4096);
        let room = out.capacity() - out.len();
        let out_before = z.total_out();
        let rest = data.get(usize::try_from(z.total_in()).ok()?..)?;
        let status = z.compress_vec(rest, &mut out, flush).ok()?;
        let made = usize::try_from(z.total_out() - out_before).ok()?;
        if status == Status::StreamEnd {
            return Some(out);
        }
        // A sync flush is complete once all input is taken and the output did not fill up.
        if !finish && u64::try_from(data.len()).ok()? == z.total_in() && made < room {
            return Some(out);
        }
    }
}

/// The byte range of an entity's name (see the module documentation). An empty range for an empty name.
fn entity_name(data: &[u8]) -> Result<Range<usize>, BlobError> {
    let not_found = |why: String| BlobError::NotFound {
        part: BlobPart::EntityName,
        why,
    };
    let short =
        |what: &str, at: usize| not_found(format!("the data ends in {what} at offset {at}"));
    let mut reader = Reader::new(data);
    reader.read_u8().map_err(|_| short("the kind byte", 0))?;
    reader
        .read_varint()
        .map_err(|_| short("the entity id", reader.position()))?;
    let total = reader
        .read_varint()
        .map_err(|_| short("the entity length", reader.position()))?;
    if usize::try_from(total).ok() != Some(reader.remaining()) {
        return Err(not_found(format!(
            "the entity length {total} is not the {} byte(s) that follow it",
            reader.remaining()
        )));
    }
    let component = reader
        .read_varint()
        .map_err(|_| short("the first component type", reader.position()))?;
    if component != 0 {
        return Err(not_found(format!(
            "the first component has type 0x{component:x}, not 0"
        )));
    }
    let body = reader
        .read_length_delimited()
        .map_err(|_| short("the first component", reader.position()))?;
    let base = body.start;
    let body = data.get(body).unwrap_or_default();
    let mut reader = Reader::new(body);
    let mut section = 0;
    while !reader.is_empty() {
        let at = reader.position();
        let token = reader
            .read_varint()
            .map_err(|_| short("a token", base + at))?;
        let ty = token & 0xF;
        if ty == 0xE {
            // END (composite kind 1) closes a section; another composite is not read.
            if (token >> 4) & 7 != 1 {
                return Err(not_found(format!(
                    "a composite token at offset {} of component 0",
                    at
                )));
            }
            section += 1;
            if section > 1 {
                break;
            }
            continue;
        }
        let field = token >> 4;
        if ty == 0xC {
            let header = reader
                .read_varint()
                .map_err(|_| short("an array header", base + reader.position()))?;
            for _ in 0..header >> 4 {
                skip_scalar(&mut reader, header & 0xF).map_err(|why| {
                    not_found(format!("{why} in an array at offset {at} of component 0"))
                })?;
            }
            continue;
        }
        if section == 1 && field == 2 && ty == 8 {
            let range = reader
                .read_length_delimited()
                .map_err(|_| short("the name", base + reader.position()))?;
            return Ok(base + range.start..base + range.end);
        }
        skip_scalar(&mut reader, ty)
            .map_err(|why| not_found(format!("{why} at offset {at} of component 0")))?;
    }
    Err(not_found(
        "the second section of component 0 has no field 2".to_owned(),
    ))
}

/// Skips one bare value of scalar token type `ty`.
fn skip_scalar(reader: &mut Reader<'_>, ty: u64) -> Result<(), String> {
    let result = match ty {
        0 | 2 => reader.read_varint().map(drop),
        4 => reader.read_slice(4).map(drop),
        6 => reader.read_slice(8).map(drop),
        8 => reader.read_length_delimited().map(drop),
        other => return Err(format!("a value of token type 0x{other:x}")),
    };
    result.map_err(|_| "the data ends inside a value".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::put_varint;

    /// An entity with component 0 laid out as in S1 (section 1: f0 "", f2 4; section 2: f0 [3 x uvarint],
    /// f1 7, f2 name, f3 f64), then one more component.
    fn entity(name: &[u8]) -> Vec<u8> {
        let mut body = vec![
            0x08, 0x00, 0x20, 0x04, 0x1E, 0x0C, 0x30, 1, 2, 3, 0x10, 0x07, 0x28,
        ];
        put_varint(&mut body, name.len() as u64);
        body.extend_from_slice(name);
        body.push(0x36);
        body.extend_from_slice(&1.5f64.to_le_bytes());
        body.push(0x1E);
        let mut components = vec![0x00];
        put_varint(&mut components, body.len() as u64);
        components.extend_from_slice(&body);
        components.extend_from_slice(&[0x2E, 0x02, 0x00, 0x1E]);
        let mut out = vec![0x00, 0x84, 0x42];
        put_varint(&mut out, components.len() as u64);
        out.extend_from_slice(&components);
        out
    }

    #[test]
    fn the_entity_name_is_found() {
        let data = entity(b"Somebody");
        let range = entity_name(&data).unwrap();
        assert_eq!(&data[range], b"Somebody");
        assert!(entity_name(&entity(b"")).unwrap().is_empty());
    }

    #[test]
    fn other_layouts_are_refused() {
        let good = entity(b"Somebody");
        // The length does not cover the rest.
        let mut longer = good.clone();
        longer.push(0);
        assert!(entity_name(&longer).is_err());
        // The first component is not type 0.
        let mut other = good.clone();
        other[4] = 0x02;
        assert!(entity_name(&other).is_err());
        // A composite before the name.
        let mut composite = good.clone();
        composite[11] = 0x2E;
        assert!(entity_name(&composite).is_err());
        // Cut short anywhere.
        for cut in 0..good.len() - 6 {
            assert!(entity_name(&good[..cut]).is_err(), "cut at {cut}");
        }
    }

    #[test]
    fn zlib_streams_round_trip() {
        let data = entity(b"Somebody").repeat(3);
        for finish in [true, false] {
            let compressed = deflate(&data, finish).unwrap();
            let (inflated, finished, consumed) = inflate(&compressed).unwrap();
            assert_eq!(inflated.as_slice(), data.as_slice());
            assert_eq!(finished, finish);
            assert_eq!(consumed, compressed.len());
        }
        assert!(inflate(b"\x78\x01garbage").is_err());
        assert!(inflate(b"").is_err());
    }
}

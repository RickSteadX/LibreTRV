// Port of `harvest_strings` from spikes/content_census.py (this project's own code, documented in
// docs/research/s6-content-census.md §1), which refines P4's desync-proof scan (AallynReed/
// BetterTroveTools, MIT, commit 2f9e1a853dc3392aca22ee8a6c75b05c16f340fb: utils/binfab_reader.py
// harvest_strings). See THIRD_PARTY_NOTICES.md.

//! Schema-free string harvest: every length-prefixed UTF-8 string behind a string-capable key,
//! plus printable text that no key explains.
//!
//! Runs of printable UTF-8 are found first; inside each run a key and a uleb length in front of the
//! text are checked, so a string keeps its exact extent even when the next key byte is printable.
//! Accepted keys are nibble 8 (a string field), nibble 4 (a vector element, as in vectors of
//! strings) and the single byte `01` (INFERRED: the key token of a string-keyed map entry). Where the
//! bytes allow two readings, the one whose chain of strings explains more of the run wins.
//!
//! In 103-455 this finds 1,284,949 strings of 3 or more bytes across all binfabs (473,162
//! distinct), 96.7% of them behind a key. Strings under about six bytes can be printable bytes of a
//! number (`33 33 33 3f` is the float 0.7).

use std::borrow::Cow;
use std::collections::HashMap;

use super::entity_header;

/// Text start offsets tried from each scan position.
const CANDIDATE_WINDOW: usize = 8;
/// Text start offsets tried after each string while scoring a chain.
const CHAIN_WINDOW: usize = 3;

/// The key in front of a harvested string.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StringKey {
    /// `key >> 4`.
    pub field: u64,
    /// `key & 0xF`: 8, 4, or 1 for the map-entry key `01`.
    pub wire: u8,
}

/// A string found by [`harvest_strings`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarvestedString<'a> {
    /// Offset of the key, or of the text for loose text.
    pub offset: usize,
    /// The key, or `None` for loose text no key explains.
    pub key: Option<StringKey>,
    /// The text (invalid UTF-8 replaced).
    pub text: Cow<'a, str>,
}

/// Harvests strings from a binfab, starting after the entity header if there is one.
///
/// Keyed strings shorter than `min_len` bytes are skipped (they still advance the scan); loose text
/// must be at least `max(4, min_len)` bytes. Every reported string contains an ASCII letter or digit.
pub fn harvest_strings(data: &[u8], min_len: usize) -> Vec<HarvestedString<'_>> {
    let start = entity_header(data).map_or(0, |h| h.content_start);
    harvest_strings_from(data, start, min_len)
}

/// [`harvest_strings`] from an explicit start offset.
pub fn harvest_strings_from(data: &[u8], start: usize, min_len: usize) -> Vec<HarvestedString<'_>> {
    let mut out = Vec::new();
    let mut search = start;
    while let Some((run_start, run_end)) = next_run(data, search) {
        let mut chains = Chains::new(run_end);
        let mut s = run_start;
        let mut loose_from = run_start;
        // Key and length bytes of the next string may not reuse text already reported.
        let mut floor = start;
        while s < run_end {
            let Some(hit) = string_at(data, s, floor, &mut chains) else {
                s += 1;
                continue;
            };
            add_loose(&mut out, data, loose_from, hit.key_pos, min_len);
            let text_end = hit.text_pos + hit.len;
            let bytes = &data[hit.text_pos..text_end];
            if hit.len >= min_len && has_ascii_alnum(bytes) {
                out.push(HarvestedString {
                    offset: hit.key_pos,
                    key: Some(StringKey {
                        field: hit.key >> 4,
                        wire: (hit.key & 0xF) as u8,
                    }),
                    text: String::from_utf8_lossy(bytes),
                });
            }
            s = text_end;
            loose_from = text_end;
            floor = text_end;
        }
        add_loose(&mut out, data, loose_from, run_end, min_len);
        search = run_end;
    }
    out
}

fn has_ascii_alnum(bytes: &[u8]) -> bool {
    bytes.iter().any(u8::is_ascii_alphanumeric)
}

fn add_loose<'a>(
    out: &mut Vec<HarvestedString<'a>>,
    data: &'a [u8],
    from: usize,
    to: usize,
    min_len: usize,
) {
    if to < from || to - from < min_len.max(4) {
        return;
    }
    let bytes = &data[from..to];
    if has_ascii_alnum(bytes) {
        out.push(HarvestedString {
            offset: from,
            key: None,
            text: String::from_utf8_lossy(bytes),
        });
    }
}

/// Length of the printable UTF-8 unit at `pos`: printable ASCII, or a 2-, 3- or 4-byte sequence
/// with the lead-byte ranges of the census regex (which, like it, does not reject surrogates or
/// overlong 3-byte forms).
fn unit_len(data: &[u8], pos: usize) -> Option<usize> {
    let lead = *data.get(pos)?;
    let continuation = |n: usize| {
        data.get(pos + 1..pos + 1 + n)
            .is_some_and(|tail| tail.iter().all(|b| (0x80..=0xBF).contains(b)))
    };
    match lead {
        0x20..=0x7E => Some(1),
        0xC2..=0xDF if continuation(1) => Some(2),
        0xE0..=0xEF if continuation(2) => Some(3),
        0xF0..=0xF4 if continuation(3) => Some(4),
        _ => None,
    }
}

/// The next maximal run of printable units starting at or after `from`.
fn next_run(data: &[u8], from: usize) -> Option<(usize, usize)> {
    let mut start = from;
    while start < data.len() {
        if let Some(first) = unit_len(data, start) {
            let mut end = start + first;
            while let Some(len) = unit_len(data, end) {
                end += len;
            }
            return Some((start, end));
        }
        start += 1;
    }
    None
}

/// A key + uleb length + text reading.
#[derive(Debug, Clone, Copy)]
struct Candidate {
    key_pos: usize,
    key: u64,
    text_pos: usize,
    len: usize,
}

/// A uleb that starts at `pos` and must end exactly at `limit`.
fn length_ending_at(data: &[u8], pos: usize, limit: usize) -> Option<usize> {
    let mut value = 0usize;
    for (i, at) in (pos..limit).enumerate() {
        let byte = data[at];
        value |= usize::from(byte & 0x7F) << (7 * i);
        if byte < 0x80 {
            return (at + 1 == limit).then_some(value);
        }
    }
    None
}

/// A 1-3 byte key ending just before `pos` that can precede a string. A byte >= 0x80 in front of
/// the last key byte may continue this key or end the previous value, so the longest acceptable
/// reading wins.
fn key_ending_at(data: &[u8], pos: usize, floor: usize) -> Option<(usize, u64)> {
    if pos == 0 || pos - 1 < floor || data[pos - 1] >= 0x80 {
        return None;
    }
    for nbytes in [3, 2, 1] {
        let Some(start) = pos.checked_sub(nbytes).filter(|&s| s >= floor) else {
            continue;
        };
        if data[start..pos - 1].iter().any(|&b| b < 0x80) {
            continue;
        }
        let key = data[start..pos]
            .iter()
            .enumerate()
            .fold(0u64, |key, (i, &b)| key | (u64::from(b & 0x7F) << (7 * i)));
        if matches!(key & 0xF, 4 | 8) || (nbytes == 1 && key == 1) {
            return Some((start, key));
        }
    }
    None
}

/// The reading whose text starts exactly at `text_pos`, if any.
fn candidate_at(data: &[u8], text_pos: usize, run_end: usize, floor: usize) -> Option<Candidate> {
    for len_bytes in 1..=3 {
        let Some(len_pos) = text_pos.checked_sub(len_bytes) else {
            break;
        };
        if len_pos == 0 || len_pos - 1 < floor {
            break;
        }
        let Some(len) = length_ending_at(data, len_pos, text_pos) else {
            continue;
        };
        if len < 1 || text_pos + len > run_end {
            continue;
        }
        if let Some((key_pos, key)) = key_ending_at(data, len_pos, floor) {
            return Some(Candidate {
                key_pos,
                key,
                text_pos,
                len,
            });
        }
    }
    None
}

/// Readings whose text starts in `[from, from + window)`, at most one per start.
fn candidates(
    data: &[u8],
    from: usize,
    run_end: usize,
    floor: usize,
    window: usize,
) -> impl Iterator<Item = Candidate> {
    (from..run_end.min(from + window))
        .filter_map(move |text_pos| candidate_at(data, text_pos, run_end, floor))
}

/// The ends of the chains of strings followed inside one run, by start offset.
///
/// A chain from a given offset always takes the same path (each step takes the first reading
/// whose text starts within [`CHAIN_WINDOW`] bytes), and many candidates join the same chains, so
/// remembering where each offset's chain ends keeps a long run linear instead of quadratic without
/// changing any result.
struct Chains {
    run_end: usize,
    ends: HashMap<usize, usize>,
}

impl Chains {
    fn new(run_end: usize) -> Self {
        Self {
            run_end,
            ends: HashMap::new(),
        }
    }

    /// Where the chain of strings starting at `from` stops.
    fn end_from(&mut self, data: &[u8], from: usize) -> usize {
        let mut visited = Vec::new();
        let mut end = from;
        let last = loop {
            if end >= self.run_end {
                break end;
            }
            if let Some(&known) = self.ends.get(&end) {
                break known;
            }
            visited.push(end);
            match candidates(data, end, self.run_end, end, CHAIN_WINDOW).next() {
                Some(next) => end = next.text_pos + next.len,
                None => break end,
            }
        };
        for at in visited {
            self.ends.insert(at, last);
        }
        last
    }
}

/// How far a chain of strings starting with `candidate` explains the run; a tail of up to two
/// key/length bytes counts as explained.
fn reach(data: &[u8], candidate: Candidate, chains: &mut Chains) -> usize {
    let end = chains.end_from(data, candidate.text_pos + candidate.len);
    if chains.run_end - end <= 2 {
        chains.run_end
    } else {
        end
    }
}

/// The best reading at `s`. Bytes in front of a real string can also parse as a shorter key and
/// length, and a short real string can be swallowed by a longer false one, so candidates are scored
/// by [`reach`]; ties go to the earliest text start.
fn string_at(data: &[u8], s: usize, floor: usize, chains: &mut Chains) -> Option<Candidate> {
    let mut found = candidates(data, s, chains.run_end, floor, CANDIDATE_WINDOW);
    let first = found.next()?;
    let Some(second) = found.next() else {
        return Some(first);
    };
    let mut best = first;
    let mut best_reach = reach(data, first, chains);
    for candidate in std::iter::once(second).chain(found) {
        let r = reach(data, candidate, chains);
        // Candidates come in increasing text start, so `>` keeps the earliest among equals.
        if r > best_reach {
            best = candidate;
            best_reach = r;
        }
    }
    Some(best)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Offset, (field, wire) and text of each harvested string.
    type Summary<'a> = (usize, Option<(u64, u8)>, &'a str);

    fn texts<'a>(found: &'a [HarvestedString<'a>]) -> Vec<Summary<'a>> {
        found
            .iter()
            .map(|h| (h.offset, h.key.map(|k| (k.field, k.wire)), h.text.as_ref()))
            .collect()
    }

    #[test]
    fn keyed_strings() {
        // f0 "$DisplayName_Gunslinger" (key 08, length 0x17) then f1 "" then f3 "abc".
        let mut data = vec![0x08, 0x17];
        data.extend(b"$DisplayName_Gunslinger");
        data.extend([0x18, 0x00, 0x38, 0x03]);
        data.extend(b"abc");
        let found = harvest_strings(&data, 3);
        assert_eq!(
            texts(&found),
            [
                (0, Some((0, 8)), "$DisplayName_Gunslinger"),
                (27, Some((3, 8)), "abc")
            ]
        );
        // min_len filters short strings but keeps scanning past them.
        assert_eq!(
            texts(&harvest_strings(&data, 4)),
            [(0, Some((0, 8)), "$DisplayName_Gunslinger")]
        );
    }

    #[test]
    fn printable_length_bytes_and_vector_keys() {
        // `64 08 4a "J2023/..."` (the census's example): key 0x08 with length 0x4a = 74, where the
        // length byte 'J' is printable and starts the run. The bytes also read as key 0x64 with
        // length 8 ("J2023/pl"); the reading whose chain explains the whole run wins.
        let text = b"2023/placeables/some_long_name_for_a_blueprint_reference_0001.blueprint_x";
        assert_eq!(text.len(), 73);
        let mut data = vec![0x00, 0x64, 0x08, 0x4a];
        data.extend(text);
        data.push(b'!');
        let found = harvest_strings(&data, 3);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].offset, 2);
        assert_eq!(found[0].key, Some(StringKey { field: 0, wire: 8 }));
        assert_eq!(found[0].text.len(), 74);
        // A vector element key (0x14 = element 1) and the map-entry key 01.
        let data = [
            0x14, 0x05, b'h', b'e', b'l', b'l', b'o', 0x01, 0x03, b'k', b'e', b'y', 0x9F,
        ];
        assert_eq!(
            texts(&harvest_strings(&data, 3)),
            [(0, Some((1, 4)), "hello"), (7, Some((0, 1)), "key")]
        );
    }

    #[test]
    fn loose_text_and_utf8() {
        // Printable text with no key in front, and a two-byte UTF-8 string ("café").
        let mut data = vec![0xFF, 0xFF];
        data.extend(b"loose text here");
        data.extend([0x00, 0x08, 0x05]);
        data.extend("café".as_bytes());
        let found = harvest_strings(&data, 3);
        assert_eq!(
            texts(&found),
            [(2, None, "loose text here"), (18, Some((0, 8)), "café")]
        );
        // No ASCII letter or digit: not reported.
        assert!(harvest_strings(&[0x08, 0x04, b'-', b'-', b'-', b'-'], 1).is_empty());
    }

    #[test]
    fn entity_header_is_skipped() {
        // kind 0x36, 00, length 9: "08 07 'abcdefg'" lies in the content.
        let data = [
            0x36, 0x00, 0x09, 0x08, 0x07, b'a', b'b', b'c', b'd', b'e', b'f', b'g',
        ];
        assert_eq!(
            texts(&harvest_strings(&data, 3)),
            [(3, Some((0, 8)), "abcdefg")]
        );
    }

    #[test]
    fn arbitrary_bytes_never_panic() {
        let mut state = 0x1234_5678_9abc_def1u64;
        for _ in 0..2000 {
            let data: Vec<u8> = (0..(state % 80))
                .map(|_| {
                    state ^= state << 13;
                    state ^= state >> 7;
                    state ^= state << 17;
                    if state.is_multiple_of(2) {
                        b'a' + (state % 26) as u8
                    } else {
                        state as u8
                    }
                })
                .collect();
            for h in harvest_strings(&data, 1) {
                assert!(h.offset < data.len());
            }
        }
    }

    /// `string_at` as the census writes it: every candidate's chain is followed from scratch.
    fn string_at_unmemoized(
        data: &[u8],
        s: usize,
        run_end: usize,
        floor: usize,
    ) -> Option<Candidate> {
        let reach = |candidate: Candidate| {
            let mut end = candidate.text_pos + candidate.len;
            while end < run_end {
                match candidates(data, end, run_end, end, CHAIN_WINDOW).next() {
                    Some(next) => end = next.text_pos + next.len,
                    None => break,
                }
            }
            if run_end - end <= 2 { run_end } else { end }
        };
        let all: Vec<Candidate> = candidates(data, s, run_end, floor, CANDIDATE_WINDOW).collect();
        let mut best = *all.first()?;
        let mut best_reach = reach(best);
        for &candidate in &all[1..] {
            let r = reach(candidate);
            if r > best_reach {
                (best, best_reach) = (candidate, r);
            }
        }
        Some(best)
    }

    #[test]
    fn remembered_chains_choose_like_the_census() {
        // Key, length and printable bytes in proportions that give overlapping readings.
        let mut state = 0x0bad_5eed_dead_beefu64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        const BYTES: &[u8] = b"\x08\x18\x28\x14\x24\x01\x03\x05\x21\x2a\x30\x48(8H$Dabc/._";
        for _ in 0..400 {
            let len = 64 + (next() % 400) as usize;
            let data: Vec<u8> = (0..len)
                .map(|_| BYTES[next() as usize % BYTES.len()])
                .collect();
            let mut search = 0;
            while let Some((run_start, run_end)) = next_run(&data, search) {
                let mut chains = Chains::new(run_end);
                for s in run_start..run_end {
                    for floor in [0, s.saturating_sub(2)] {
                        let remembered = string_at(&data, s, floor, &mut chains)
                            .map(|c| (c.key_pos, c.text_pos, c.len));
                        let fresh = string_at_unmemoized(&data, s, run_end, floor)
                            .map(|c| (c.key_pos, c.text_pos, c.len));
                        assert_eq!(remembered, fresh, "{data:02x?} at {s}, floor {floor}");
                    }
                }
                search = run_end;
            }
        }
    }

    #[test]
    fn long_printable_runs_stay_linear() {
        // Every '(' reads as key 0x28 (field 2, string) and length 40, so every offset has several
        // candidates whose chains run to the end of the run: quadratic without the memo (an 80 KB
        // run took about 70 ms in release, and time grew fourfold per doubling).
        let mut data = b"\x08\x19$DisplayName_Gunslinger_X\x00".to_vec();
        data.extend(vec![b'('; 1 << 20]);
        let found = harvest_strings(&data, 3);
        assert_eq!(
            texts(&found),
            [(0, Some((0, 8)), "$DisplayName_Gunslinger_X")]
        );
    }
}

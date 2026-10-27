//! Oodle 1, Granny's compression type 2: an LZ coder over an adaptive arithmetic coder
//! (docs/research/w13c-granny-swings.md section 2).
//!
//! Ported from nwn2mdk's `nwn2mdk-lib/gr2_decompress.cpp` (Arbos, commit
//! `2e11e0d2a765d0e60f974f31846efdd220fd48ef`; the file is under the Boost Software License 1.0
//! and names its origin, Beren Minor's Granny decoder for xoreos-tools; see
//! `THIRD_PARTY_NOTICES.md`), and checked against the 103-457 exe (FACT, `FUN_1400dbf40`,
//! `granny_oodle1_compression.cpp`): the input is padded with zeros to a multiple of 4, three
//! 12-byte parameter blocks come first (nine words), and the coder starts at byte 36 with the
//! numerator `byte >> 1` and the denominator `0x80`. Every read and copy here is bounded; reads
//! past the input see zeros, as the exe's padding gives, up to 8 bytes.

use super::GrannyError;

/// How far past the input the coder may read (zeros); ours: the exe pads to a multiple of 4 and
/// the coder looks one byte ahead.
const OVERRUN: usize = 8;
/// The coder's range for symbol weights.
const RANGE: u32 = 0x4000;

/// The arithmetic decoder.
struct Coder<'a> {
    data: &'a [u8],
    at: usize,
    numer: u32,
    denom: u32,
    next_denom: u32,
}

impl Coder<'_> {
    fn byte(&self, i: usize) -> Result<u32, GrannyError> {
        match self.data.get(i) {
            Some(&b) => Ok(u32::from(b)),
            None if i < self.data.len() + OVERRUN => Ok(0),
            None => Err(GrannyError::Oodle("read past the end of the input")),
        }
    }

    fn decode(&mut self, max: u32) -> Result<u32, GrannyError> {
        if max == 0 {
            return Err(GrannyError::Oodle("a symbol range of zero"));
        }
        while self.denom <= 0x80_0000 {
            self.numer = (self.numer << 8)
                | ((self.byte(self.at)? << 7) & 0x80)
                | ((self.byte(self.at + 1)? >> 1) & 0x7F);
            self.at += 1;
            self.denom <<= 8;
        }
        self.next_denom = self.denom / max;
        if self.next_denom == 0 {
            return Err(GrannyError::Oodle("coder range underflow"));
        }
        Ok((self.numer / self.next_denom).min(max - 1))
    }

    fn commit(&mut self, max: u32, value: u32, width: u32) {
        self.numer = self.numer.wrapping_sub(self.next_denom.wrapping_mul(value));
        if value + width < max {
            self.denom = self.next_denom.wrapping_mul(width);
        } else {
            self.denom = self.denom.wrapping_sub(self.next_denom.wrapping_mul(value));
        }
    }

    fn decode_and_commit(&mut self, max: u32) -> Result<u32, GrannyError> {
        let value = self.decode(max)?;
        self.commit(max, value, 1);
        Ok(value)
    }
}

/// An adaptive table of the values seen so far, with an escape (index 0) for a new one.
struct Window {
    count_cap: usize,
    ranges: Vec<u32>,
    values: Vec<u32>,
    weights: Vec<u32>,
    total: u32,
    increase: u32,
    increase_cap: u32,
    range_rebuild: u32,
    weight_rebuild: u32,
}

/// What a window decoded: a value it knows, or a new one the caller decodes and stores.
enum Decoded {
    Known(u32),
    New,
}

impl Window {
    fn new(max_value: u32, count_cap: u32) -> Self {
        let weight_rebuild = max_value.saturating_mul(32).clamp(256, 15_160);
        let increase_cap = if max_value > 64 {
            max_value.saturating_mul(2).min(weight_rebuild / 2 - 32)
        } else {
            128
        };
        Self {
            count_cap: usize::try_from((count_cap + 1) & 0xFFFF).unwrap_or(usize::MAX),
            ranges: vec![0, RANGE],
            values: vec![0],
            weights: vec![4],
            total: 4,
            increase: 4,
            increase_cap,
            range_rebuild: 8,
            weight_rebuild,
        }
    }

    fn rebuild_ranges(&mut self) -> Result<(), GrannyError> {
        if self.total == 0 {
            return Err(GrannyError::Oodle("a window without weight"));
        }
        let weight = 8 * RANGE / self.total;
        self.ranges.clear();
        let mut start = 0u32;
        for w in &self.weights {
            self.ranges.push(start & 0xFFFF);
            start = start.wrapping_add(w * weight / 8);
        }
        self.ranges.push(RANGE);
        if self.increase > self.increase_cap / 2 {
            self.range_rebuild = self.total + self.increase_cap;
        } else {
            self.increase *= 2;
            self.range_rebuild = self.total + self.increase;
        }
        Ok(())
    }

    fn rebuild_weights(&mut self) {
        for w in &mut self.weights {
            *w /= 2;
        }
        self.total = self.weights.iter().sum();
        let mut i = 1;
        while i < self.weights.len() {
            while i < self.weights.len() && self.weights[i] == 0 {
                self.weights.swap_remove(i);
                self.values.swap_remove(i);
            }
            i += 1;
        }
        // The heaviest (the first of them) goes last.
        if self.weights.len() > 1 {
            let mut best = 1;
            for (j, w) in self.weights.iter().enumerate().skip(1) {
                if *w > self.weights[best] {
                    best = j;
                }
            }
            let last = self.weights.len() - 1;
            self.weights.swap(best, last);
            self.values.swap(best, last);
        }
        if self.weights.len() < self.count_cap && self.weights[0] == 0 {
            self.weights[0] = 1;
            self.total += 1;
        }
    }

    fn decode(&mut self, coder: &mut Coder<'_>) -> Result<Decoded, GrannyError> {
        if self.total >= self.range_rebuild {
            if self.range_rebuild >= self.weight_rebuild {
                self.rebuild_weights();
            }
            self.rebuild_ranges()?;
        }
        let value = coder.decode(RANGE)?;
        // The last range starting at or below the value.
        let index = self
            .ranges
            .partition_point(|&start| start <= value)
            .checked_sub(1)
            .ok_or(GrannyError::Oodle("value below every range"))?;
        let (start, end) = (
            self.ranges[index],
            *self
                .ranges
                .get(index + 1)
                .ok_or(GrannyError::Oodle("value above every range"))?,
        );
        coder.commit(RANGE, start, end - start);
        let weight = self
            .weights
            .get_mut(index)
            .ok_or(GrannyError::Oodle("range without a weight"))?;
        *weight += 1;
        self.total += 1;
        if index > 0 {
            return Ok(Decoded::Known(self.values[index]));
        }
        if self.weights.len() >= self.ranges.len() && coder.decode_and_commit(2)? == 1 {
            let fresh = u32::try_from(self.weights.len() - self.ranges.len() + 1).unwrap_or(0);
            let index = self.ranges.len()
                + usize::try_from(coder.decode_and_commit(fresh)?).unwrap_or(usize::MAX)
                - 1;
            let weight = self
                .weights
                .get_mut(index)
                .ok_or(GrannyError::Oodle("escape past the window"))?;
            *weight += 2;
            self.total += 2;
            return Ok(Decoded::Known(self.values[index]));
        }
        self.values.push(0);
        self.weights.push(2);
        self.total += 2;
        if self.weights.len() == self.count_cap {
            self.total -= self.weights[0];
            self.weights[0] = 0;
        }
        Ok(Decoded::New)
    }

    /// A value: a known one, or a new one decoded below `max` and remembered.
    fn value(&mut self, coder: &mut Coder<'_>, max: u32) -> Result<u32, GrannyError> {
        match self.decode(coder)? {
            Decoded::Known(value) => Ok(value),
            Decoded::New => {
                let value = coder.decode_and_commit(max)?;
                if let Some(last) = self.values.last_mut() {
                    *last = value;
                }
                Ok(value)
            }
        }
    }
}

/// One stream's parameters (12 bytes, bit fields in two words then four bytes).
#[derive(Debug, Clone, Copy)]
struct Parameters {
    decoded_max: u32,
    backref_max: u32,
    decoded_count: u32,
    highbit_count: u32,
    sizes: [u8; 4],
}

impl Parameters {
    fn read(bytes: &[u8]) -> Self {
        let word =
            |i: usize| u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
        let (a, b) = (word(0), word(4));
        Self {
            decoded_max: a & 0x1FF,
            backref_max: a >> 9,
            decoded_count: b & 0x1FF,
            highbit_count: b >> 19,
            sizes: [bytes[8], bytes[9], bytes[10], bytes[11]],
        }
    }
}

/// The back-reference lengths of the four largest size symbols.
const LONG_SIZES: [u32; 4] = [128, 192, 256, 512];

struct Dictionary {
    decoded: u32,
    backref_size: usize,
    params: Parameters,
    low_max: u32,
    low: Window,
    high: Window,
    mid: Vec<Window>,
    literals: Vec<Window>,
    sizes: Vec<Window>,
}

impl Dictionary {
    fn new(params: Parameters) -> Self {
        let low_max = (params.backref_max + 1).min(4);
        let mid_max = (params.backref_max / 4 + 1).min(256);
        let high_max = params.backref_max / 1024 + 1;
        let mut sizes = Vec::with_capacity(65);
        for i in 0..4 {
            for _ in 0..16 {
                sizes.push(Window::new(64, u32::from(params.sizes[3 - i])));
            }
        }
        sizes.push(Window::new(64, u32::from(params.sizes[0])));
        Self {
            decoded: 0,
            backref_size: 0,
            params,
            low_max,
            low: Window::new(low_max - 1, low_max),
            high: Window::new(high_max - 1, params.highbit_count + 1),
            mid: (0..high_max)
                .map(|_| Window::new(mid_max - 1, mid_max))
                .collect(),
            literals: (0..4)
                .map(|_| Window::new(params.decoded_max.wrapping_sub(1), params.decoded_count))
                .collect(),
            sizes,
        }
    }

    /// Decodes one literal or back-reference onto `out` (the section so far), at most `cap` bytes
    /// in all.
    fn block(
        &mut self,
        coder: &mut Coder<'_>,
        out: &mut Vec<u8>,
        cap: usize,
    ) -> Result<(), GrannyError> {
        let size = self.sizes[self.backref_size].value(coder, 65)?;
        self.backref_size = usize::try_from(size).unwrap_or(usize::MAX);
        if self.backref_size > 64 {
            return Err(GrannyError::Oodle(
                "back-reference size symbol out of range",
            ));
        }
        if self.backref_size == 0 {
            let window = &mut self.literals[out.len() % 4];
            let value = window.value(coder, self.params.decoded_max)?;
            if out.len() >= cap {
                return Err(GrannyError::Oodle("output overrun"));
            }
            out.push((value & 0xFF) as u8);
            self.decoded += 1;
            return Ok(());
        }
        let length = match self.backref_size {
            n @ 1..=60 => u32::try_from(n).unwrap_or(0) + 1,
            n => LONG_SIZES[n - 61],
        };
        let range = self.params.backref_max.min(self.decoded);
        let low = self.low.value(coder, self.low_max)?;
        let high = self.high.value(coder, range / 1024 + 1)?;
        let mid_window = self
            .mid
            .get_mut(usize::try_from(high).unwrap_or(usize::MAX))
            .ok_or(GrannyError::Oodle("back-reference high bits out of range"))?;
        let mid = mid_window.value(coder, (range / 4 + 1).min(256))?;
        let offset = usize::try_from((high << 10) + (mid << 2) + low + 1).unwrap_or(usize::MAX);
        let length = usize::try_from(length).unwrap_or(usize::MAX);
        self.decoded = self
            .decoded
            .saturating_add(u32::try_from(length).unwrap_or(u32::MAX));
        let pos = out.len();
        if offset > pos {
            return Err(GrannyError::Oodle("back-reference before the output"));
        }
        if length > cap - pos {
            return Err(GrannyError::Oodle("back-reference past the output"));
        }
        for i in pos..pos + length {
            let byte = out[i - offset];
            out.push(byte);
        }
        Ok(())
    }
}

/// Decompresses a section of `len` bytes whose three parts end at `first16`, `first8` and `len`.
///
/// # Errors
///
/// [`GrannyError::Oodle`] for an input too short, a read past it beyond the padding, or a
/// literal or back-reference that leaves the output.
pub fn decode(
    input: &[u8],
    first16: usize,
    first8: usize,
    len: usize,
) -> Result<Vec<u8>, GrannyError> {
    let mut out = Vec::new();
    out.try_reserve_exact(len)
        .map_err(|_| GrannyError::Limit("Oodle 1 output"))?;
    if input.is_empty() {
        return if len == 0 {
            Ok(out)
        } else {
            Err(GrannyError::Oodle("no input for the output"))
        };
    }
    if input.len() < 37 {
        return Err(GrannyError::Oodle("input shorter than its parameters"));
    }
    if first16 > first8 || first8 > len {
        return Err(GrannyError::Header("section stream ends out of order"));
    }
    let mut coder = Coder {
        data: input,
        at: 36,
        numer: u32::from(input[36] >> 1),
        denom: 0x80,
        next_denom: 0,
    };
    for (i, end) in [first16, first8, len].into_iter().enumerate() {
        let params = Parameters::read(&input[i * 12..i * 12 + 12]);
        if out.len() >= end {
            continue;
        }
        let mut dictionary = Dictionary::new(params);
        while out.len() < end {
            dictionary.block(&mut coder, &mut out, len)?;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_start_as_the_reference_says() {
        let w = Window::new(64, 10);
        assert_eq!(
            (w.weight_rebuild, w.increase_cap, w.count_cap),
            (2048, 128, 11)
        );
        let w = Window::new(511, 300);
        assert_eq!((w.weight_rebuild, w.increase_cap), (15_160, 1022));
        let w = Window::new(3, 4);
        assert_eq!(w.weight_rebuild, 256);
    }

    #[test]
    fn parameters_unpack() {
        let a: u32 = 0x100 | (1000 << 9);
        let b: u32 = 300 | (7 << 19);
        let mut bytes = a.to_le_bytes().to_vec();
        bytes.extend_from_slice(&b.to_le_bytes());
        bytes.extend_from_slice(&[1, 2, 3, 4]);
        let p = Parameters::read(&bytes);
        assert_eq!(
            (
                p.decoded_max,
                p.backref_max,
                p.decoded_count,
                p.highbit_count,
                p.sizes
            ),
            (0x100, 1000, 300, 7, [1, 2, 3, 4])
        );
    }

    #[test]
    fn bad_input_never_panics() {
        assert!(decode(&[], 0, 0, 0).unwrap().is_empty());
        assert!(decode(&[], 0, 0, 1).is_err());
        assert!(decode(&[0; 10], 0, 0, 1).is_err());
        let mut seed = 0x9E37_79B9u32;
        for round in 0..300 {
            let mut data = Vec::new();
            // Plausible parameters: 256 literals, small back-references.
            for _ in 0..3 {
                let a: u32 = 256 | ((round % 5000) << 9);
                let b: u32 = 256 | (3 << 19);
                data.extend_from_slice(&a.to_le_bytes());
                data.extend_from_slice(&b.to_le_bytes());
                data.extend_from_slice(&[8, 8, 8, 8]);
            }
            for _ in 0..64 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                data.push((seed >> 24) as u8);
            }
            let _ = decode(&data, 10, 20, 400);
        }
    }
}

//! BitKnit 2, Granny's compression type 4: an LZ coder whose commands travel in two interleaved
//! rANS streams with adaptive models (docs/research/w13c-granny-swings.md section 2).
//!
//! Ported from pybg3's `src/rans.h` (Mackenzie Straight, MIT License, commit
//! `3b02e59bb4484c27e49e51ee9d83e8a9d09df4ed`; see `THIRD_PARTY_NOTICES.md`), restated after
//! libbg3's `docs/bitknit2.txt` (same author and licence), and checked against the 103-457 exe:
//! one stream's decoder `FUN_1400ee0d0` starts its eight copy-offset cache entries and its last
//! offset at 1, both rANS states at `0x10000` and the cache order at `0xFAC688` (eight 3-bit
//! slots 0..7), and feeds 16 zero bytes after the input (FACT). The port is bounded and checked:
//! every read and copy is range checked and a stream that does not end in the rest state is an
//! error.

use super::GrannyError;

/// The word every stream starts with (FACT, both references and every file of the install).
pub const MAGIC: u16 = 0x75B1;

/// How many zero words the decoder may read past the input's end: the exe feeds 16 zero bytes
/// after the input (FACT, `FUN_1400ee0d0`).
const PAD_WORDS: usize = 8;

/// Probability resolution: model frequencies sum to 2^15.
const FREQ_BITS: u32 = 15;
const FREQ_TOTAL: u32 = 1 << FREQ_BITS;
/// Symbols a model sees between two adaptations.
const ADAPT_INTERVAL: u32 = 1024;
/// The rANS states are refilled below 2^16, a 16-bit word at a time.
const REFILL: u32 = 1 << 16;
/// Output is coded in quanta that end at 64 KiB boundaries.
const QUANTUM: usize = 1 << 16;

/// An adaptive model over `N` symbols whose last `min_probable` start at the least frequency.
#[derive(Clone)]
struct Model<const N: usize> {
    /// `sums[i]`: the frequencies of the symbols below `i`; `sums[N]` is 2^15.
    sums: Vec<u32>,
    /// What each symbol has gathered since the last adaptation.
    seen: Vec<u32>,
    count: u32,
    incr: u32,
    last_incr: u32,
}

impl<const N: usize> Model<N> {
    fn new(min_probable: usize) -> Self {
        let n = u32::try_from(N).unwrap_or(u32::MAX);
        let m = u32::try_from(min_probable).unwrap_or(0);
        let equal = n - m;
        let mut sums = vec![0u32; N + 1];
        for (i, sum) in (0u32..).zip(sums.iter_mut()) {
            *sum = if i < equal {
                (FREQ_TOTAL - m) * i / equal
            } else {
                FREQ_TOTAL - n + i
            };
        }
        let incr = (FREQ_TOTAL - n) / ADAPT_INTERVAL;
        Self {
            sums,
            seen: vec![1; N],
            count: 0,
            incr,
            last_incr: 1 + FREQ_TOTAL - n - incr * ADAPT_INTERVAL,
        }
    }

    /// The symbol whose range holds `code` (below 2^15).
    fn find(&self, code: u32) -> usize {
        // sums[0] is 0 and sums[N] is 2^15 > code: the symbol is the last i with sums[i] <= code.
        self.sums[1..].partition_point(|&sum| sum <= code)
    }

    fn observe(&mut self, symbol: usize) {
        self.seen[symbol] += self.incr;
        self.count = (self.count + 1) % ADAPT_INTERVAL;
        if self.count != 0 {
            return;
        }
        self.seen[symbol] += self.last_incr;
        let mut sum = 0u32;
        for i in 1..=N {
            sum = sum.wrapping_add(self.seen[i - 1]);
            // The references average in 32-bit unsigned arithmetic and keep 16 bits; the same
            // wrap here.
            let old = self.sums[i];
            self.sums[i] = old.wrapping_add(sum.wrapping_sub(old) / 2) & 0xFFFF;
            self.seen[i - 1] = 1;
        }
    }
}

/// The input as little-endian 16-bit words, with the exe's zero padding after it.
struct Words<'a> {
    data: &'a [u8],
    /// Next word, counted in words.
    at: usize,
}

impl Words<'_> {
    fn words(&self) -> usize {
        self.data.len() / 2
    }

    fn peek(&self) -> Option<u16> {
        let i = self.at.checked_mul(2)?;
        let bytes = self.data.get(i..i.checked_add(2)?)?;
        Some(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn pop(&mut self) -> Result<u32, GrannyError> {
        let word = match self.peek() {
            Some(word) => word,
            None if self.at < self.words() + PAD_WORDS => 0,
            None => return Err(GrannyError::BitKnit("read past the end of the input")),
        };
        self.at += 1;
        Ok(u32::from(word))
    }
}

struct State {
    one: u32,
    two: u32,
}

impl State {
    fn refill(bits: &mut u32, src: &mut Words<'_>) -> Result<(), GrannyError> {
        if *bits < REFILL {
            *bits = (*bits << 16) | src.pop()?;
        }
        Ok(())
    }

    /// `n` raw bits (below 16) from the current state, then the other state is current.
    fn bits(&mut self, n: u32, src: &mut Words<'_>) -> Result<u32, GrannyError> {
        let value = self.one & ((1 << n) - 1);
        self.one >>= n;
        Self::refill(&mut self.one, src)?;
        std::mem::swap(&mut self.one, &mut self.two);
        Ok(value)
    }

    /// A symbol of `model` from the current state, then the other state is current.
    fn symbol<const N: usize>(
        &mut self,
        model: &mut Model<N>,
        src: &mut Words<'_>,
    ) -> Result<usize, GrannyError> {
        let code = self.one & (FREQ_TOTAL - 1);
        let symbol = model.find(code);
        let low = model.sums[symbol];
        let freq = model
            .sums
            .get(symbol + 1)
            .and_then(|high| high.checked_sub(low))
            .filter(|&freq| freq > 0)
            .ok_or(GrannyError::BitKnit("a model has an empty symbol"))?;
        self.one = (self.one >> FREQ_BITS)
            .checked_mul(freq)
            .and_then(|v| v.checked_add(code - low))
            .ok_or(GrannyError::BitKnit("rANS state overflow"))?;
        Self::refill(&mut self.one, src)?;
        std::mem::swap(&mut self.one, &mut self.two);
        model.observe(symbol);
        Ok(symbol)
    }
}

/// The copy-offset cache: eight offsets, most recent first.
struct Cache([u32; 8]);

impl Cache {
    fn hit(&mut self, index: usize) -> u32 {
        let value = self.0[index];
        self.0.copy_within(0..index, 1);
        self.0[0] = value;
        value
    }

    /// A new offset goes second to last, the second to last becomes the last.
    fn insert(&mut self, value: u32) {
        self.0[7] = self.0[6];
        self.0[6] = value;
    }
}

/// One stream's decoder.
struct Decoder {
    commands: [Model<300>; 4],
    cache_refs: [Model<40>; 4],
    offset_lengths: Model<21>,
    cache: Cache,
    /// The offset literals are coded against.
    delta: usize,
    /// Where this stream's output starts in the buffer the models' index is taken from (the
    /// exe's output pointer modulo 4).
    base: usize,
}

/// Decodes one BitKnit stream from `input` into exactly `len` bytes; `base` is where the output
/// lies in its section (the models are picked by the output position modulo 4). Returns the
/// output and how many input bytes the stream used.
///
/// # Errors
///
/// [`GrannyError::BitKnit`] for a missing magic, a read past the input (beyond the exe's
/// padding), a copy outside the output or a quantum that does not end in the rest state.
pub fn decode(input: &[u8], len: usize, base: usize) -> Result<(Vec<u8>, usize), GrannyError> {
    let mut out = Vec::new();
    out.try_reserve_exact(len)
        .map_err(|_| GrannyError::Limit("BitKnit output"))?;
    let mut src = Words { data: input, at: 0 };
    if src.peek() != Some(MAGIC) {
        return Err(GrannyError::BitKnit("no BitKnit magic"));
    }
    src.at = 1;
    let mut decoder = Decoder {
        commands: std::array::from_fn(|_| Model::new(36)),
        cache_refs: std::array::from_fn(|_| Model::new(0)),
        offset_lengths: Model::new(0),
        cache: Cache([1; 8]),
        delta: 1,
        base,
    };
    while out.len() < len {
        if src.at >= src.words() {
            return Err(GrannyError::BitKnit("input ends before the output"));
        }
        decoder.quantum(&mut src, &mut out, len)?;
    }
    let used = src.at.saturating_mul(2).min(input.len());
    Ok((out, used))
}

impl Decoder {
    fn quantum(
        &mut self,
        src: &mut Words<'_>,
        out: &mut Vec<u8>,
        len: usize,
    ) -> Result<(), GrannyError> {
        let end = len.min((out.len() & !(QUANTUM - 1)) + QUANTUM);
        // A zero word: the quantum is stored as it is.
        if src.peek() == Some(0) {
            src.at += 1;
            let from = src.at * 2;
            let take = (input_left(src)).min(end - out.len());
            out.extend_from_slice(&src.data[from..from + take]);
            src.at += take / 2;
            return Ok(());
        }
        let mut state = initial_state(src)?;
        if out.is_empty() {
            let first = state.bits(8, src)?;
            out.push(u8::try_from(first).unwrap_or_default());
        }
        while out.len() < end {
            let pos = out.len();
            let model = (self.base + pos) % 4;
            let command = state.symbol(&mut self.commands[model], src)?;
            if command < 256 {
                let back = pos
                    .checked_sub(self.delta)
                    .ok_or(GrannyError::BitKnit("literal before the output"))?;
                let byte = u8::try_from(command).unwrap_or_default();
                out.push(byte.wrapping_add(out[back]));
                continue;
            }
            let length = if command < 288 {
                command - 254
            } else {
                let width = u32::try_from(command - 287).unwrap_or(0);
                let extra = state.bits(width, src)?;
                (1usize << width) + usize::try_from(extra).unwrap_or(0) + 32
            };
            let cache_ref = state.symbol(&mut self.cache_refs[model], src)?;
            let offset = if cache_ref < 8 {
                self.cache.hit(cache_ref)
            } else {
                let width = state.symbol(&mut self.offset_lengths, src)?;
                let width = u32::try_from(width).unwrap_or(0);
                let mut extra = u64::from(state.bits(width % 16, src)?);
                if width >= 16 {
                    extra = (extra << 16) | u64::from(src.pop()?);
                }
                let offset = (32u64 << width) + (extra << 5) - 32
                    + u64::try_from(cache_ref - 7).unwrap_or(0);
                let offset = u32::try_from(offset)
                    .map_err(|_| GrannyError::BitKnit("copy offset out of range"))?;
                self.cache.insert(offset);
                offset
            };
            let offset = usize::try_from(offset).unwrap_or(usize::MAX);
            if offset == 0 || offset > pos {
                return Err(GrannyError::BitKnit("copy from before the output"));
            }
            if length > len - pos {
                return Err(GrannyError::BitKnit("copy past the output"));
            }
            self.delta = offset;
            for i in pos..pos + length {
                let byte = out[i - offset];
                out.push(byte);
            }
        }
        if state.one != REFILL || state.two != REFILL {
            return Err(GrannyError::BitKnit(
                "a quantum does not end in the rest state",
            ));
        }
        Ok(())
    }
}

fn input_left(src: &Words<'_>) -> usize {
    src.data.len().saturating_sub(src.at * 2)
}

/// The two states of a quantum, from its initialisation words (module docs of the references:
/// the split position, then the high bits to the first state and the low ones to the second).
fn initial_state(src: &mut Words<'_>) -> Result<State, GrannyError> {
    let high = src.pop()?;
    let low = src.pop()?;
    let mut merged = (high << 16) | low;
    let split = merged & 15;
    merged >>= 4;
    State::refill(&mut merged, src)?;
    let mut one = merged >> split;
    State::refill(&mut one, src)?;
    let low = src.pop()?;
    let two = (((merged << 16) | low) & ((1 << (16 + split)) - 1)) | (1 << (16 + split));
    Ok(State { one, two })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A stream whose only quantum is stored: the magic, a zero word, the bytes.
    pub(crate) fn stored(bytes: &[u8]) -> Vec<u8> {
        let mut out = MAGIC.to_le_bytes().to_vec();
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(bytes);
        out
    }

    #[test]
    fn a_stored_quantum_comes_back() {
        let data: Vec<u8> = (0..=255u8).cycle().take(1000).collect();
        let (out, used) = decode(&stored(&data), data.len(), 0).unwrap();
        assert_eq!(out, data);
        assert_eq!(used, data.len() + 4);
    }

    #[test]
    fn models_start_as_the_references_say() {
        let commands = Model::<300>::new(36);
        assert_eq!(commands.sums[0], 0);
        assert_eq!(commands.sums[264], FREQ_TOTAL - 36);
        assert_eq!(commands.sums[300], FREQ_TOTAL);
        assert_eq!(commands.find(0), 0);
        assert_eq!(commands.find(FREQ_TOTAL - 1), 299);
        let lengths = Model::<21>::new(0);
        assert_eq!(lengths.sums[21], FREQ_TOTAL);
        // Every symbol has room.
        assert!(lengths.sums.windows(2).all(|w| w[0] < w[1]));
    }

    /// A stream made by hand: one rANS quantum holding a single byte, 0x41. Encoding it means
    /// running the decoder backwards: the first byte is 8 raw bits taken from state one, which
    /// must then be 2^16 again; so state one starts at 2^24 + 0x41, before refill.
    #[test]
    fn a_hand_built_rans_quantum_decodes() {
        // initial_state: merged = (high << 16) | low; split = merged & 15; merged >>= 4;
        // one = merged >> split (refilled if small); two = 2^(16+split) + low bits.
        // Take split 0: merged >> 4 = one = 0x0100_0041, so (high, low) = 0x1000_0410 | 0.
        // two = ((merged << 16 | w) & 0xFFFF) | 0x1_0000 must be 0x1_0000: w = 0 and the low 16
        // bits of merged << 16 are 0.
        // pop 8 bits from one: 0x41, one = 0x1_0000 (no refill), swap: one = two = 0x1_0000.
        let mut stream = MAGIC.to_le_bytes().to_vec();
        for word in [0x1000u16, 0x0410, 0x0000] {
            stream.extend_from_slice(&word.to_le_bytes());
        }
        let (out, _) = decode(&stream, 1, 0).unwrap();
        assert_eq!(out, [0x41]);
    }

    #[test]
    fn bad_streams_are_errors() {
        assert!(decode(&[], 1, 0).is_err());
        assert!(decode(&[0x12, 0x34], 1, 0).is_err());
        // A quantum not in the rest state: change the hand-built one's last word.
        let mut stream = MAGIC.to_le_bytes().to_vec();
        for word in [0x1000u16, 0x0410, 0x0001] {
            stream.extend_from_slice(&word.to_le_bytes());
        }
        assert!(decode(&stream, 1, 0).is_err());
        // Random bytes after a magic never panic.
        let mut seed = 0x1234_5678u32;
        for _ in 0..200 {
            let mut data = MAGIC.to_le_bytes().to_vec();
            for _ in 0..64 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                data.push((seed >> 24) as u8);
            }
            let _ = decode(&data, 300, 0);
        }
    }
}

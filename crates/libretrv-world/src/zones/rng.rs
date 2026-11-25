//! The random number generators of the client's zone layout (FACT,
//! docs/research/w2-zone-layout-and-map.md section 4.3): the LCG that jitters a hex's site,
//! Marsaglia's xorshift128 that ring and weighted zones draw from, and TinyMT32, which places
//! scattered zones. All three are the published algorithms with the exe's constants.

/// One step of the LCG `u ← 1103515245 u + 12345` (32-bit) that jitters a site (FACT,
/// `FUN_140951bc0`, `FUN_140952d70`).
#[must_use]
pub(crate) fn lcg(u: u32) -> u32 {
    u.wrapping_mul(1_103_515_245).wrapping_add(12_345)
}

/// A source of 32-bit draws with the client's range rule.
pub(crate) trait Draw {
    /// The next 32-bit value.
    fn next_u32(&mut self) -> u32;

    /// A value in `lo..hi` as `FUN_140832520` draws it: `lo` itself when the bounds are equal,
    /// without a draw; the bounds swapped when `hi < lo`; else `lo + next mod (hi − lo)`.
    fn range(&mut self, lo: i32, hi: i32) -> i32 {
        if lo == hi {
            return lo;
        }
        let (lo, hi) = if hi < lo { (hi, lo) } else { (lo, hi) };
        let span = hi.wrapping_sub(lo) as u32;
        lo.wrapping_add((self.next_u32() % span) as i32)
    }
}

/// Marsaglia's xorshift128 with the client's start values: x 123456789, y 362436069 and
/// z 521288629, and w the seed (FACT, vtable `0x141147060`, step `FUN_140554670`).
#[derive(Debug, Clone)]
pub(crate) struct XorShift128 {
    x: u32,
    y: u32,
    z: u32,
    w: u32,
}

impl XorShift128 {
    /// The generator the client starts from `w`.
    #[must_use]
    pub(crate) const fn new(w: u32) -> Self {
        Self {
            x: 123_456_789,
            y: 362_436_069,
            z: 521_288_629,
            w,
        }
    }
}

impl Draw for XorShift128 {
    fn next_u32(&mut self) -> u32 {
        let t = self.x ^ (self.x << 11);
        self.x = self.y;
        self.y = self.z;
        self.z = self.w;
        self.w = ((self.w >> 11) ^ t) >> 8 ^ self.w ^ t;
        self.w
    }
}

/// TinyMT32 (Saito and Matsumoto) with mat1 0x8F7011EE, mat2 0xFC78FF1F and tmat 0x3793FDFF
/// (FACT, `FUN_140832110` and its seeding `FUN_140537a60`, draw `FUN_140832280`), the reference
/// generator's parameters.
#[derive(Debug, Clone)]
pub(crate) struct TinyMt32 {
    status: [u32; 4],
}

impl TinyMt32 {
    const MAT1: u32 = 0x8F70_11EE;
    const MAT2: u32 = 0xFC78_FF1F;
    const TMAT: u32 = 0x3793_FDFF;

    /// The generator seeded as the reference `tinymt32_init` seeds it.
    #[must_use]
    pub(crate) fn new(seed: u32) -> Self {
        let mut status = [seed, Self::MAT1, Self::MAT2, Self::TMAT];
        for i in 1..8u32 {
            let prev = status[((i - 1) & 3) as usize];
            status[(i & 3) as usize] ^=
                i.wrapping_add(1_812_433_253u32.wrapping_mul(prev ^ (prev >> 30)));
        }
        if status[0] & 0x7FFF_FFFF == 0 && status[1] == 0 && status[2] == 0 && status[3] == 0 {
            status = [
                u32::from(b'T'),
                u32::from(b'I'),
                u32::from(b'N'),
                u32::from(b'Y'),
            ];
        }
        let mut mt = Self { status };
        for _ in 0..8 {
            mt.next_state();
        }
        mt
    }

    fn next_state(&mut self) {
        let [s0, s1, s2, s3] = self.status;
        let mut x = (s0 & 0x7FFF_FFFF) ^ s1 ^ s2;
        x ^= x << 1;
        let y = s3 ^ (s3 >> 1) ^ x;
        let mask = 0u32.wrapping_sub(y & 1);
        self.status = [
            s1,
            s2 ^ (Self::MAT1 & mask),
            x ^ (y << 10) ^ (Self::MAT2 & mask),
            y,
        ];
    }
}

impl Draw for TinyMt32 {
    fn next_u32(&mut self) -> u32 {
        self.next_state();
        let t1 = self.status[0].wrapping_add(self.status[2] >> 8);
        let mut t0 = self.status[3] ^ t1;
        if t1 & 1 != 0 {
            t0 ^= Self::TMAT;
        }
        t0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xorshift128_gives_marsaglias_published_values() {
        // With Marsaglia's own w = 88675123 the first values of xor128 are these.
        let mut rng = XorShift128::new(88_675_123);
        let first: Vec<u32> = (0..4).map(|_| rng.next_u32()).collect();
        assert_eq!(
            first,
            [3_701_687_786, 458_299_110, 2_500_872_618, 3_633_119_408]
        );
    }

    #[test]
    fn tinymt32_gives_the_reference_check_values() {
        // The reference implementation's check output for seed 1 with these parameters.
        let mut rng = TinyMt32::new(1);
        let first: Vec<u32> = (0..5).map(|_| rng.next_u32()).collect();
        assert_eq!(
            first,
            [
                2_545_341_989,
                981_918_433,
                3_715_302_833,
                2_387_538_352,
                3_591_001_365
            ]
        );
    }

    #[test]
    fn ranges_follow_the_clients_rule() {
        let mut rng = XorShift128::new(7);
        assert_eq!(rng.range(5, 5), 5);
        // Equal bounds draw nothing: the next draw is the generator's first.
        let mut fresh = XorShift128::new(7);
        assert_eq!(rng.next_u32(), fresh.next_u32());
        for _ in 0..1000 {
            let v = rng.range(3, 10);
            assert!((3..10).contains(&v));
            let w = rng.range(10, 3);
            assert!((3..10).contains(&w));
        }
    }

    #[test]
    fn the_jitter_lcg_is_the_ansi_one() {
        assert_eq!(lcg(0), 12_345);
        assert_eq!(lcg(1), 1_103_527_590);
        assert_eq!(lcg(u32::MAX), 12_345u32.wrapping_sub(1_103_515_245));
    }
}

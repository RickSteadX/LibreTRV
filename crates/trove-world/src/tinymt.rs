//! TinyMT64, the generator of the owner's predicted shots (docs/abilities-plan.md step 2;
//! docs/research/abilities-icemage.md section 3.7).
//!
//! A shot of the own client is predicted: its shooter spawns the bullet at once with the next
//! draw of a TinyMT64 as its id, and the authority draws from its own copy for the bullet it
//! fires, whose spawn carries the draw (field 7) so that the client matches it with its own
//! (FACT, note section 3.7; that the draw becomes field 7 is INFERRED there). The generator sits
//! in the combat input (0x6A +0x108), made at its first draw and seeded with the owner's entity
//! id (`FUN_140767360`), and the client's `ResyncRNG (i64 seed)` seeds it again
//! (`FUN_140767070`). So troved keeps one per player ([`crate::abilities::Prediction`]), seeded
//! with its entity id at each world join; the interaction draws once per `SetProjectileOrigin`
//! received, as it arrives, and seeds it again at `ResyncRNG`, in the client's order
//! ([`crate::abilities`], plan step 3).
//!
//! The exe's generator is the reference TinyMT64 (Saito and Matsumoto's `tinymt64.c`) with its
//! own parameters, FACT:
//!
//! | Part | The exe | Reference |
//! |---|---|---|
//! | Parameters `mat1`, `mat2`, `tmat` | 0x8F7011EE, 0xFC78FF1F, 0x58D02FFEFFBFFFBC (`FUN_1408321d0`, `FUN_140832590`) | 0xfa051f40, 0xffd0fff4, 0x58d02ffeffbfffbc in its check program |
//! | Seeding | `FUN_140537bc0`: status 0 = seed ^ (mat1 << 32), status 1 = mat2 ^ tmat, then seven rounds of status[i & 1] ^= i + 6364136223846793005 × (s ^ (s >> 62)) of the other, then the period certification (a state of all zero bits but status 0's top becomes 'T', 'M'); no draw after it | `tinymt64_init` |
//! | A draw | `FUN_1408323d0`: the next state, then the tempered output | `tinymt64_generate_uint64` |
//! | A seed again | `FUN_140767070` → `FUN_140832590`: the parameters and the seeding anew, whatever the state was | `tinymt64_init` |
//!
//! [`TinyMt64Of`] takes the three parameters as const generics, so the tests run the reference
//! parameters against the reference program's published output; [`TinyMt64`] is the exe's. That
//! the exe's sequence matches troved's is checked on the rig (plan step 10, gdb at
//! `FUN_140767240`).

/// The exe's `mat1` (FACT, `FUN_1408321d0`).
pub(crate) const MAT1: u32 = 0x8F70_11EE;

/// The exe's `mat2` (FACT, `FUN_1408321d0`).
pub(crate) const MAT2: u32 = 0xFC78_FF1F;

/// The exe's `tmat` (FACT, `FUN_1408321d0`).
pub(crate) const TMAT: u64 = 0x58D0_2FFE_FFBF_FFBC;

/// The seeding's multiplier (FACT, `FUN_140537bc0`, the reference's 6364136223846793005).
pub(crate) const SEED_MULTIPLIER: u64 = 0x5851_F42D_4C95_7F2D;

/// The seeding's rounds run 1 to this, less one (FACT, `FUN_140537bc0`: rounds 1 to 7, the
/// reference's `MIN_LOOP`).
pub(crate) const MIN_LOOP: u64 = 8;

/// Status 0's bits the generator uses (FACT, `FUN_1408323d0`, `FUN_140537bc0`).
pub(crate) const MASK: u64 = 0x7FFF_FFFF_FFFF_FFFF;

/// The shifts of the next state and the tempering (FACT, `FUN_1408323d0`: the reference's `SH0`,
/// `SH1` and `SH8`).
pub(crate) const SH0: u32 = 12;
/// See [`SH0`].
pub(crate) const SH1: u32 = 11;
/// See [`SH0`].
pub(crate) const SH8: u32 = 8;

/// The period certification's state, 'T' and 'M' (FACT, `FUN_140537bc0`).
pub(crate) const CERTIFIED: [u64; 2] = [b'T' as u64, b'M' as u64];

/// A TinyMT64 with the parameters `M1` (`mat1`), `M2` (`mat2`) and `T` (`tmat`) (module docs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TinyMt64Of<const M1: u32, const M2: u32, const T: u64> {
    status: [u64; 2],
}

/// The exe's generator, its parameters 0x8F7011EE, 0xFC78FF1F and 0x58D02FFEFFBFFFBC.
pub type TinyMt64 = TinyMt64Of<MAT1, MAT2, TMAT>;

impl<const M1: u32, const M2: u32, const T: u64> TinyMt64Of<M1, M2, T> {
    /// A generator seeded with `seed` (troved: the player's entity id).
    #[must_use]
    pub fn new(seed: u64) -> Self {
        let mut generator = Self { status: [0; 2] };
        generator.reseed(seed);
        generator
    }

    /// Seeds it again with `seed`, as `ResyncRNG` does: the state before does not matter.
    pub fn reseed(&mut self, seed: u64) {
        let mut status = [seed ^ (u64::from(M1) << 32), u64::from(M2) ^ T];
        for i in 1..MIN_LOOP {
            // status[i & 1] from status[(i − 1) & 1].
            let (to, from) = if i % 2 == 1 { (1, 0) } else { (0, 1) };
            let before = status[from];
            status[to] ^= i.wrapping_add(SEED_MULTIPLIER.wrapping_mul(before ^ (before >> 62)));
        }
        certify(&mut status);
        self.status = status;
    }

    /// The next draw: the next state, tempered.
    pub fn next_u64(&mut self) -> u64 {
        let [s0, s1] = self.status;
        let mut x = (s0 & MASK) ^ s1;
        x ^= x << SH0;
        x ^= x >> 32;
        x ^= x << 32;
        x ^= x << SH1;
        let odd = 0u64.wrapping_sub(x & 1);
        let s0 = s1 ^ (u64::from(M1) & odd);
        let s1 = x ^ ((u64::from(M2) << 32) & odd);
        self.status = [s0, s1];
        let mut out = s0.wrapping_add(s1);
        out ^= s0 >> SH8;
        out ^ (T & 0u64.wrapping_sub(out & 1))
    }
}

/// The period certification: a state whose bits are all zero, status 0's top bit aside, would
/// never leave zero, so it becomes 'T', 'M' (FACT, `FUN_140537bc0`).
fn certify(status: &mut [u64; 2]) {
    if status[0] & MASK == 0 && status[1] == 0 {
        *status = CERTIFIED;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The parameters of the TinyMT distribution's own 64-bit check (`check64`).
    type Reference = TinyMt64Of<0xfa05_1f40, 0xffd0_fff4, 0x58d0_2ffe_ffbf_ffbc>;

    /// That check's published output for seed 1, its first ten 64-bit draws; [`Plain`] gives the
    /// same.
    const REFERENCE_SEED_1: [u64; 10] = [
        15_503_804_787_016_557_143,
        17_280_942_441_431_881_838,
        2_177_846_447_079_362_065,
        10_087_979_609_567_186_558,
        8_925_138_365_609_588_954,
        13_030_236_470_185_662_861,
        4_821_755_207_395_923_002,
        11_414_418_928_600_017_220,
        18_168_456_707_151_075_513,
        1_749_899_882_787_913_913,
    ];

    /// TinyMT64 as the reference C reads, written out again step by step, for any parameters.
    struct Plain {
        status: [u64; 2],
        mat1: u64,
        mat2: u64,
        tmat: u64,
    }

    impl Plain {
        fn new(seed: u64, mat1: u32, mat2: u32, tmat: u64) -> Self {
            let (mat1, mat2) = (u64::from(mat1), u64::from(mat2));
            let mut status = [seed ^ (mat1 << 32), mat2 ^ tmat];
            let mut i: u64 = 1;
            while i < 8 {
                let j = (i & 1) as usize;
                let k = ((i - 1) & 1) as usize;
                let p = status[k];
                let product = 6_364_136_223_846_793_005u64.wrapping_mul(p ^ (p >> 62));
                status[j] ^= i.wrapping_add(product);
                i += 1;
            }
            if (status[0] & 0x7fff_ffff_ffff_ffff) == 0 && status[1] == 0 {
                status = [84, 77];
            }
            Self {
                status,
                mat1,
                mat2,
                tmat,
            }
        }

        fn generate(&mut self) -> u64 {
            // tinymt64_next_state
            self.status[0] &= 0x7fff_ffff_ffff_ffff;
            let mut x = self.status[0] ^ self.status[1];
            x ^= x << 12;
            x ^= x >> 32;
            x ^= x << 32;
            x ^= x << 11;
            self.status[0] = self.status[1];
            self.status[1] = x;
            if x & 1 == 1 {
                self.status[0] ^= self.mat1;
                self.status[1] ^= self.mat2 << 32;
            }
            // tinymt64_temper
            let mut t = self.status[0].wrapping_add(self.status[1]);
            t ^= self.status[0] >> 8;
            if t & 1 == 1 {
                t ^= self.tmat;
            }
            t
        }
    }

    #[test]
    fn the_reference_parameters_give_the_reference_programs_published_output() {
        let mut generator = Reference::new(1);
        let drawn: Vec<u64> = (0..10).map(|_| generator.next_u64()).collect();
        assert_eq!(drawn, REFERENCE_SEED_1);
    }

    #[test]
    fn the_exes_parameters_draw_as_a_plain_implementation_of_the_reference() {
        for seed in [0, 1, 7, 0x1234_5678, 0xDEAD_BEEF_0042, u64::MAX] {
            let mut ours = TinyMt64::new(seed);
            let mut plain = Plain::new(seed, MAT1, MAT2, TMAT);
            for draw in 0..256 {
                assert_eq!(
                    ours.next_u64(),
                    plain.generate(),
                    "seed {seed}, draw {draw}"
                );
            }
        }
        // And the reference parameters, past the published ten.
        let mut ours = Reference::new(42);
        let mut plain = Plain::new(42, 0xfa05_1f40, 0xffd0_fff4, 0x58d0_2ffe_ffbf_ffbc);
        assert!((0..256).all(|_| ours.next_u64() == plain.generate()));
    }

    #[test]
    fn a_seed_draws_the_same_sequence_every_time_and_a_reseed_starts_it_again() {
        let draws = |generator: &mut TinyMt64| (0..32).map(|_| generator.next_u64()).collect();
        let mut first = TinyMt64::new(1_000_007);
        let sequence: Vec<u64> = draws(&mut first);
        assert_eq!(sequence, draws(&mut TinyMt64::new(1_000_007)));
        assert_ne!(sequence, draws(&mut TinyMt64::new(1_000_008)));
        // Reseeded midway, whatever it drew before, it starts the seed's sequence again.
        first.reseed(1_000_007);
        assert_eq!(first, TinyMt64::new(1_000_007));
        assert_eq!(sequence, draws(&mut first));
        first.reseed(99);
        assert_eq!(first, TinyMt64::new(99));
    }

    #[test]
    fn the_period_certification_replaces_a_state_that_would_stay_zero() {
        let mut zero = [0, 0];
        certify(&mut zero);
        assert_eq!(zero, CERTIFIED);
        // Status 0's top bit is not used, so it counts as zero.
        let mut top = [1 << 63, 0];
        certify(&mut top);
        assert_eq!(top, [84, 77]);
        // Any other state is kept.
        for state in [[1, 0], [0, 1], [1 << 62, 0]] {
            let mut kept = state;
            certify(&mut kept);
            assert_eq!(kept, state);
        }
        // A certified state draws, and leaves zero at once.
        let mut generator = TinyMt64 { status: CERTIFIED };
        assert_ne!(generator.next_u64(), 0);
        assert_ne!(generator.status, [0, 0]);
    }
}

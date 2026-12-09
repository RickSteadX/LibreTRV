//! Delve ratings: the math the steppers, the public queue and the tiers share
//! (data/delves/rating.yaml).
//!
//! - **Pairs.** An account has one private [`Pair`] and one public pair per class
//!   (crate::delves::store), each the path and boss ratings DelvePlayerData f3 and f4 show
//!   (OBSERVED: the private pair runs on unbroken across a class switch, and the public run started
//!   from another pair).
//! - **Score.** Σ = 400·log2(2^(Rp/400) + 2^(Rb/400)) ([`RatingData::score`]), worked in f32 steps:
//!   this reproduces the private gateways' s15 and the public f28.f0 to the bit, where f64 is one
//!   ulp off (OBSERVED, 4 of 4). Its depth is Σ·0.02, cut, as the stepper reads it (FACT). A
//!   group's is the mean strength's (ours).
//! - **Path share.** f28.f4 = 2^((Rp − Σ)/400) ([`RatingData::share`]), the form that gives the
//!   observed bits.
//! - **Tier update.** Each part moves its own rating: R += K·(S − E) ([`RatingData::rated`]). S
//!   comes from the part's seconds ([`Curve::score`]; OBSERVED to 285 s on the path, ours past it).
//!   E is ours: a base-10 logistic with an offset per part, fitted to the 14 private updates
//!   ([`RatingData::expected`]).
//! - **DSVC f4.** P and B, the seconds where S meets E ([`RatingData::target`]; INFERRED, clamped).
//! - **Boards.** The DelveDepth value, depth + 1 − √(t/10800) ([`RatingData::board_value`];
//!   OBSERVED 9 of 9).

use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

use crate::DelveKind;
use crate::data::DataError;

/// A rating pair: the path rating (DelvePlayerData f3, Rp) and the boss rating (f4, Rb). The store
/// keeps each as the f64 of its f32, which reads back to the same bits.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "StoredPair", into = "StoredPair")]
pub struct Pair {
    /// Rp, moved at each tier's postpath.
    pub path: f32,
    /// Rb, moved at each boss death.
    pub boss: f32,
}

/// A [`Pair`] as the store keeps it.
#[derive(Serialize, Deserialize)]
struct StoredPair {
    path: f64,
    boss: f64,
}

impl From<StoredPair> for Pair {
    fn from(stored: StoredPair) -> Self {
        Self::new(stored.path as f32, stored.boss as f32)
    }
}

impl From<Pair> for StoredPair {
    fn from(pair: Pair) -> Self {
        Self {
            path: f64::from(pair.path),
            boss: f64::from(pair.boss),
        }
    }
}

impl Pair {
    /// The pair of `path` and `boss`.
    #[must_use]
    pub const fn new(path: f32, boss: f32) -> Self {
        Self { path, boss }
    }

    /// Its rating of `part`.
    #[must_use]
    pub const fn get(self, part: Part) -> f32 {
        match part {
            Part::Path => self.path,
            Part::Boss => self.boss,
        }
    }

    /// Sets its rating of `part`.
    pub fn set(&mut self, part: Part, rating: f32) {
        match part {
            Part::Path => self.path = rating,
            Part::Boss => self.boss = rating,
        }
    }
}

/// A tier's rated parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    /// The path: rated in the postpath frame, its seconds T.f1 − T.f0.
    Path,
    /// The boss: rated in the boss-death frame, its seconds T.f3 − T.f2.
    Boss,
}

/// data/delves/rating.yaml (its comments give each value's source).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RatingData {
    /// Both ratings of a pair nobody has rated yet.
    pub default: f32,
    /// Σ's scale.
    pub score_scale: f32,
    /// Rating per depth.
    pub depth_unit: f32,
    /// Added to Σ for a public start.
    pub public_offset: f32,
    /// K of a private tier.
    pub k_private: f32,
    /// K of a public tier.
    pub k_public: f32,
    /// E's form.
    pub expected: Expected,
    /// S of the path.
    pub path_score: Curve,
    /// S of the boss.
    pub boss_score: Curve,
    /// The seconds P is held within.
    pub p_clamp: [u32; 2],
    /// The seconds B is held within.
    pub b_clamp: [u32; 2],
    /// The DelveDepth boards' horizon, seconds.
    pub horizon_s: f64,
}

/// E = 1/(1 + base^((depth_unit·depth + c − R)/scale)), `c` by part.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expected {
    /// The logistic's base.
    pub base: f64,
    /// Its scale.
    pub scale: f64,
    /// The path's offset.
    pub c_path: f64,
    /// The boss's offset.
    pub c_boss: f64,
}

/// A part's score S from its seconds t: 1 up to `full_s`, then down `1/slope_s` a second to 0.5 at
/// `knee_s`, then 0.5·(1 − (t − knee_s)/tail_s), never below 0.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Curve {
    /// The seconds that still score 1.
    pub full_s: f64,
    /// Where the first line meets 0.5.
    pub knee_s: f64,
    /// The first line's seconds per whole score.
    pub slope_s: f64,
    /// The second line's seconds from 0.5 to 0, doubled: it is 0 at `knee_s + tail_s`.
    pub tail_s: f64,
}

impl Curve {
    /// S at `t` seconds.
    #[must_use]
    pub fn score(&self, t: f64) -> f32 {
        let score = if t <= self.full_s {
            1.0
        } else if t <= self.knee_s {
            1.0 - (t - self.full_s) / self.slope_s
        } else {
            0.5 * (1.0 - (t - self.knee_s) / self.tail_s)
        };
        score.max(0.0) as f32
    }

    /// The seconds whose S is `expected` (S⁻¹), each line carried on past its ends: `full_s` at 1
    /// and above, past `knee_s + tail_s` below 0.
    #[must_use]
    pub fn seconds(&self, expected: f64) -> f64 {
        if expected >= 1.0 {
            self.full_s
        } else if expected >= 0.5 {
            self.full_s + (1.0 - expected) * self.slope_s
        } else {
            self.knee_s + (1.0 - 2.0 * expected) * self.tail_s
        }
    }

    /// Why the curve is refused: a line that does not fall, or a first line that misses 0.5 at the
    /// knee, where [`Curve::seconds`] would jump.
    fn refusal(&self) -> Option<&'static str> {
        let falls = self.slope_s > 0.0 && self.tail_s > 0.0 && self.knee_s >= self.full_s;
        let meets = (self.full_s + 0.5 * self.slope_s - self.knee_s).abs() < 1e-6;
        match (falls, meets) {
            (false, _) => Some("slope_s and tail_s must be above 0 and knee_s at least full_s"),
            (true, false) => {
                Some("the first line must meet 0.5 at knee_s (full_s + slope_s/2 = knee_s)")
            }
            (true, true) => None,
        }
    }
}

const RATING_YAML: &str = include_str!("../../../../data/delves/rating.yaml");

impl RatingData {
    /// The data file built into the binary.
    ///
    /// # Panics
    ///
    /// Never: this module's test reads it.
    pub fn builtin() -> &'static Self {
        static BUILTIN: LazyLock<RatingData> =
            LazyLock::new(|| RatingData::parse(RATING_YAML).expect("built-in delve rating data"));
        &BUILTIN
    }

    /// The data of the file's text.
    ///
    /// # Errors
    ///
    /// A [`DataError`] for a text that does not parse, a scale, unit or base not above 0, a curve
    /// [`Curve::seconds`] cannot invert, or a clamp whose low end is above its high one.
    pub fn parse(text: &str) -> Result<Self, DataError> {
        let data: Self = serde_norway::from_str(text)
            .map_err(|error| DataError(format!("delves/rating.yaml: {error}")))?;
        let expected = &data.expected;
        let positive = [
            f64::from(data.score_scale),
            f64::from(data.depth_unit),
            expected.base,
            expected.scale,
            data.horizon_s,
        ];
        let refused = [
            (
                !positive.iter().all(|value| *value > 0.0),
                Some("a scale, the depth unit, the base or the horizon is not above 0"),
            ),
            (true, data.path_score.refusal()),
            (true, data.boss_score.refusal()),
            (
                data.p_clamp[0] > data.p_clamp[1] || data.b_clamp[0] > data.b_clamp[1],
                Some("a clamp's low end is above its high one"),
            ),
        ];
        let why = refused
            .into_iter()
            .find_map(|(refused, why)| why.filter(|_| refused));
        match why {
            Some(why) => Err(DataError(format!("delves/rating.yaml: {why}"))),
            None => Ok(data),
        }
    }

    /// The pair nobody has rated yet.
    #[must_use]
    pub const fn default_pair(&self) -> Pair {
        Pair::new(self.default, self.default)
    }

    /// A rating's strength, 2^(R/scale), in f32 steps.
    fn strength(&self, rating: f32) -> f32 {
        f64::from(rating / self.score_scale).exp2() as f32
    }

    /// The score of strengths summing to `sum` over `count` pairs, scale·log2(sum/count) in f32
    /// steps; `None` when the sum is out of f32's reach.
    fn score_of(&self, sum: f32, count: usize) -> Option<f32> {
        let mean = sum / count as f32;
        let fits = mean.is_finite() && mean > 0.0;
        fits.then(|| (f64::from(mean).log2() as f32) * self.score_scale)
    }

    /// [`RatingData::score_of`] worked in f64 from the largest rating, for ratings whose strengths
    /// f32 cannot hold.
    fn wide_score(&self, ratings: &[f32], count: usize) -> f32 {
        let scale = f64::from(self.score_scale);
        let top = ratings.iter().copied().fold(f32::MIN, f32::max);
        let top = f64::from(top);
        let sum: f64 = ratings
            .iter()
            .map(|rating| ((f64::from(*rating) - top) / scale).exp2())
            .sum();
        (top + scale * (sum / count as f64).log2()) as f32
    }

    /// Σ of a pair: the gateway's s15 for the private pair, before the public offset for a class's
    /// public pair.
    #[must_use]
    pub fn score(&self, pair: Pair) -> f32 {
        let sum = self.strength(pair.path) + self.strength(pair.boss);
        let wide = || self.wide_score(&[pair.path, pair.boss], 1);
        self.score_of(sum, 1).unwrap_or_else(wide)
    }

    /// A pair's path share, f28.f4: 2^((Rp − Σ)/scale), which is Qp/(Qp + Qb) and gives the
    /// observed bits.
    #[must_use]
    pub fn share(&self, pair: Pair) -> f32 {
        f64::from((pair.path - self.score(pair)) / self.score_scale).exp2() as f32
    }

    /// The score of a group, scale·log2 of its pairs' mean strength (ours, gap-2-2 §1.2); a lone
    /// pair's is its [`RatingData::score`] to the bit. `None` for no pair.
    #[must_use]
    pub fn group_score(&self, pairs: &[Pair]) -> Option<f32> {
        if pairs.is_empty() {
            return None;
        }
        let strengths = pairs
            .iter()
            .map(|pair| self.strength(pair.path) + self.strength(pair.boss));
        let sum = strengths.fold(0.0_f32, |sum, strength| sum + strength);
        let ratings: Vec<f32> = pairs
            .iter()
            .flat_map(|pair| [pair.path, pair.boss])
            .collect();
        let wide = || self.wide_score(&ratings, pairs.len());
        Some(self.score_of(sum, pairs.len()).unwrap_or_else(wide))
    }

    /// A group's path share, its path strength over its whole (ours); a lone pair's is its
    /// [`RatingData::share`] to the bit. `None` for no pair.
    #[must_use]
    pub fn group_share(&self, pairs: &[Pair]) -> Option<f32> {
        match pairs {
            [] => None,
            [pair] => Some(self.share(*pair)),
            pairs => {
                let score = f64::from(self.group_score(pairs)?);
                let scale = f64::from(self.score_scale);
                let count = pairs.len() as f64;
                let paths = pairs
                    .iter()
                    .map(|pair| ((f64::from(pair.path) - score) / scale).exp2());
                Some((paths.sum::<f64>() / count) as f32)
            }
        }
    }

    /// The public start f28.f0 of a group queued on their classes' public pairs: its score plus the
    /// public offset, less `offset_depths` depths (the group's own offset, the queue's data; 0
    /// alone). `None` for no pair.
    #[must_use]
    pub fn public_start(&self, pairs: &[Pair], offset_depths: u32) -> Option<f32> {
        let score = self.group_score(pairs)?;
        Some(score + self.public_offset - self.depth_unit * offset_depths as f32)
    }

    /// The depth of a score as the stepper reads it, score·(1/depth_unit) in f32, cut (FACT:
    /// (int)(s15·0.02)); 0 below 0.
    #[must_use]
    pub fn depth(&self, score: f32) -> u32 {
        (score * (1.0 / self.depth_unit)).max(0.0) as u32
    }

    /// K of a tier of `kind`; `None` for a Challenge delve, which moves no rating (ours, not
    /// built).
    #[must_use]
    pub fn k(&self, kind: DelveKind) -> Option<f32> {
        match kind {
            DelveKind::Private => Some(self.k_private),
            DelveKind::Public => Some(self.k_public),
            DelveKind::Challenge => None,
        }
    }

    /// The score curve of `part`.
    #[must_use]
    pub const fn curve(&self, part: Part) -> &Curve {
        match part {
            Part::Path => &self.path_score,
            Part::Boss => &self.boss_score,
        }
    }

    /// S of `part` done in `seconds`: what T.f8 (path) or T.f10 (boss) shows.
    #[must_use]
    pub fn tier_score(&self, part: Part, seconds: f64) -> f32 {
        self.curve(part).score(seconds)
    }

    /// E of `part` at `depth` for a player rated `rating` in it.
    #[must_use]
    pub fn expected(&self, part: Part, depth: u32, rating: f32) -> f64 {
        let form = &self.expected;
        let offset = match part {
            Part::Path => form.c_path,
            Part::Boss => form.c_boss,
        };
        let tier = f64::from(self.depth_unit) * f64::from(depth);
        let power = (tier + offset - f64::from(rating)) / form.scale;
        1.0 / (1.0 + form.base.powf(power))
    }

    /// The rating after `part` of a tier of `kind` at `depth`, scored `score`: R + K·(S − E),
    /// worked in f64 and kept in f32. `None` for a Challenge delve. The caller writes
    /// DelvePlayerData f3 or f4 only when the f32 changed.
    #[must_use]
    pub fn rated(
        &self,
        kind: DelveKind,
        part: Part,
        rating: f32,
        depth: u32,
        score: f32,
    ) -> Option<f32> {
        let k = f64::from(self.k(kind)?);
        let expected = self.expected(part, depth, rating);
        Some((f64::from(rating) + k * (f64::from(score) - expected)) as f32)
    }

    /// DSVC f4's offset of `part` for a player expected to score `expected`: P (path) or B (boss),
    /// the curve's seconds at E rounded and held within the part's clamp (INFERRED, gap-2-11 §1.5).
    #[must_use]
    pub fn target(&self, part: Part, expected: f64) -> u32 {
        let [low, high] = match part {
            Part::Path => self.p_clamp,
            Part::Boss => self.b_clamp,
        };
        let seconds = self.curve(part).seconds(expected).round();
        if seconds.is_nan() {
            return high;
        }
        seconds.clamp(f64::from(low), f64::from(high)) as u32
    }

    /// [`RatingData::target`] for a player rated `rating` in `part` at `depth`.
    #[must_use]
    pub fn target_at(&self, part: Part, depth: u32, rating: f32) -> u32 {
        self.target(part, self.expected(part, depth, rating))
    }

    /// The DelveDepth boards' value of a tier at `depth` done in `seconds` (the f32 of (T.f3 −
    /// T.f0)/1000): depth + 1 − √(seconds/horizon).
    #[must_use]
    pub fn board_value(&self, depth: u32, seconds: f32) -> f64 {
        f64::from(depth) + 1.0 - (f64::from(seconds) / self.horizon_s).sqrt()
    }
}

#[cfg(test)]
mod tests {
    use libretrv_store::{Actor, Store};

    use super::*;
    use crate::delves::store::{Bucket, DelveRecord};

    /// The capture's numbers come out of the data (gap-2-2 §1.2, §1.5; gap-2-11 §2): Σ and the
    /// public start to the bit, S of run 3's late boss, P and B at their ends, the two depth-126
    /// updates; and an account's record keeps its private pair apart from each class's public one.
    #[test]
    fn ratings_reproduce_the_capture_and_the_record_keeps_each_pair() {
        let data = RatingData::builtin();

        // Σ: the three private gateways' s15 (conns 04, 08, 12) and the public pair's, to the bit.
        let gateways = [
            (Pair::new(5902.946, 5974.8643), 0x45c6_2032),
            (Pair::new(5882.328, 5973.661), 0x45c5_ce66),
            (Pair::new(5871.9336, 5968.936), 0x45c5_93c4),
        ];
        for (pair, bits) in gateways {
            assert_eq!(data.score(pair).to_bits(), bits, "{pair:?}");
            assert_eq!(data.group_score(&[pair]).map(f32::to_bits), Some(bits));
            assert_eq!(data.depth(data.score(pair)), 126);
        }
        let public = Pair::new(5841.965, 5769.9966);
        assert_eq!(data.score(public).to_bits(), 0x45c1_f8d1);
        let start = data.public_start(&[public], 0).unwrap();
        assert_eq!(start.to_bits(), 0x45b2_58d1, "f28.f0 5707.10205");
        assert_eq!(data.depth(start), 114);
        assert_eq!(
            data.share(public).to_bits(),
            0x3f07_f89f,
            "f28.f4 0.5311374"
        );
        assert_eq!(data.group_share(&[public]), Some(data.share(public)));

        // A new account: Σ 1900, private max depth 38, public start 28; two equal pairs score as
        // one.
        let fresh = data.default_pair();
        assert_eq!(data.score(fresh), 1900.0);
        assert_eq!(data.depth(data.score(fresh)), 38);
        assert_eq!(data.depth(data.public_start(&[fresh], 0).unwrap()), 28);
        assert_eq!(data.group_score(&[fresh, fresh]), Some(1900.0));
        assert_eq!(data.group_score(&[]), None);

        // S: run 3's boss, killed 254.323 s into its phase, scores 0.09516; a path is whole to 85.
        let late = data.tier_score(Part::Boss, 254.323);
        assert!((late - 0.09516).abs() < 1e-5, "{late}");
        assert_eq!(data.tier_score(Part::Path, 85.0), 1.0);
        assert_eq!(data.tier_score(Part::Path, 285.0), 0.5);
        assert_eq!(data.tier_score(Part::Path, 700.0), 0.0);

        // P and B: the knees at E = 1, the zero points at E = 0, the clamp below that.
        assert_eq!(data.target(Part::Path, 1.0), 85);
        assert_eq!(data.target(Part::Boss, 1.0), 2);
        assert_eq!(data.target(Part::Path, 0.0), 615);
        assert_eq!(data.target(Part::Boss, 0.0), 300);
        assert_eq!(data.target(Part::Path, -0.1), 615);
        assert_eq!(data.target(Part::Boss, -0.1), 300);
        assert_eq!(data.target_at(Part::Path, 23, 5902.946), 85, "run 1: E = 1");

        // Run 3's tier 126, private K 25: path 5871.9336 → 5880.5615 (S 0.77347), boss 5968.936 →
        // 5955.0957.
        let path = data.rated(DelveKind::Private, Part::Path, 5871.9336, 126, 0.77347);
        assert_eq!(path.map(f32::to_bits), Some(5880.5615_f32.to_bits()));
        let boss = data.rated(DelveKind::Private, Part::Boss, 5968.936, 126, late);
        assert_eq!(boss.map(f32::to_bits), Some(5955.0957_f32.to_bits()));
        assert_eq!(data.k(DelveKind::Public), Some(50.0));
        assert_eq!(
            data.rated(DelveKind::Challenge, Part::Boss, 1500.0, 30, 1.0),
            None
        );

        // The DelveDepth board of run 1's tier 23 (267.905 s).
        assert_eq!(data.board_value(23, 267.905), 23.842_500_735_222_38);

        // The record: the private pair and class 4's public pair apart, both round-tripping through
        // the store; an unrated class reads the default.
        let mut store = Store::open_in_memory().unwrap();
        let operator = Actor::Admin { uid: 1, pid: 1 };
        let account = store
            .accounts()
            .allow(operator, "zq-delver", None)
            .unwrap()
            .id;
        assert_eq!(
            DelveRecord::load(&mut store, account).unwrap(),
            DelveRecord::default()
        );
        let mut record = DelveRecord::default();
        let private = Pair::new(5880.5615, 5955.0957);
        let class_4 = Pair::new(5837.889, 5738.197);
        assert!(record.set_pair(DelveKind::Private, 4, private));
        assert!(record.set_pair(DelveKind::Public, 4, class_4));
        assert!(!record.set_pair(DelveKind::Challenge, 4, class_4));
        assert!(record.reach(DelveKind::Private, 127));
        assert!(!record.reach(DelveKind::Private, 23));
        let bucket = Bucket {
            cap: 35.0,
            period_s: 6000.0,
        };
        record.throttle.touch(1_000_000, bucket);
        record.remember_world(9, 2);
        record.remember_world(10, 2);
        record.remember_world(11, 2);
        record.save(&mut store, account).unwrap();
        let kept = DelveRecord::load(&mut store, account).unwrap();
        assert_eq!(kept, record);
        assert_eq!(
            kept.pair(DelveKind::Private, 16, data),
            Some(private),
            "any class"
        );
        assert_eq!(kept.pair(DelveKind::Public, 4, data), Some(class_4));
        assert_eq!(kept.pair(DelveKind::Public, 16, data), Some(fresh));
        assert_eq!(kept.deepest.private, 127);
        assert_eq!(kept.worlds, [10, 11]);

        // The throttle drains 35 a 6000 s: 1 after the entry, 0 after 171.43 s; 35 in a row refuse
        // the 36th.
        assert_eq!(kept.throttle.level_at(1_000_000, bucket), 1.0);
        assert_eq!(kept.throttle.level_at(1_171_429, bucket), 0.0);
        let mut busy = kept.throttle;
        (1..35).for_each(|_| busy.touch(1_000_000, bucket));
        assert!(!busy.allows(1_000_000, bucket));
        assert!((busy.wait_s(1_000_000, bucket) - 171.428_57).abs() < 1e-3);
        assert!(busy.allows(1_171_429, bucket));
    }
}

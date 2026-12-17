//! A noise's distribution mapped onto a ground's observed height quantiles (ours, the Everdark's
//! first): a column whose noise is the `q` quantile of the samples stands at the data's `q`
//! height, so the ground's shares are the capture's whatever the noise's form.

use super::noise::Sampler;

/// The samples a noise's distribution is read from: a grid of this many a side.
const SAMPLES: i32 = 96;

/// Their spacing, in blocks (ours: wider than any wave, so the samples are near independent).
const SAMPLE_STEP: f32 = 211.0;

/// The distribution of a noise, read from [`SAMPLES`]² samples, and the heights its quantiles map
/// to: `height(v)` puts a column whose noise is the `q` quantile at the data's `q` height.
#[derive(Debug, Clone)]
pub(crate) struct Quantiles {
    sorted: Vec<f32>,
    heights: Vec<(f64, f64)>,
}

impl Quantiles {
    /// The distribution of `noise` and its `heights`, `(q, height)` from `q` 0 to 1.
    ///
    /// # Errors
    ///
    /// When the quantiles do not run from 0 to 1 rising, or their heights fall.
    pub(crate) fn new(noise: &Sampler, heights: Vec<(f64, f64)>) -> Result<Self, String> {
        Self::of(|a, b| noise.eval2(a, b), heights)
    }

    /// [`Quantiles::new`] of a field `noise` gives at `(x, z)`: a flood world's floor
    /// ([`super::floor`]).
    ///
    /// # Errors
    ///
    /// As [`Quantiles::new`].
    pub(crate) fn of(
        noise: impl Fn(f32, f32) -> f32,
        heights: Vec<(f64, f64)>,
    ) -> Result<Self, String> {
        let ordered = heights
            .windows(2)
            .all(|w| w[0].0 < w[1].0 && w[0].1 <= w[1].1);
        let ends =
            heights.first().map(|h| h.0) == Some(0.0) && heights.last().map(|h| h.0) == Some(1.0);
        if !ordered || !ends {
            return Err("heights: quantiles 0 to 1, rising, their heights not falling".to_owned());
        }
        let mut sorted = Vec::new();
        for i in 0..SAMPLES {
            for j in 0..SAMPLES {
                // Within an f32's whole numbers: the conversions are exact.
                sorted.push(noise(i as f32 * SAMPLE_STEP, j as f32 * SAMPLE_STEP));
            }
        }
        sorted.sort_by(f32::total_cmp);
        Ok(Self { sorted, heights })
    }

    /// The share of the samples under `v`, between neighbouring samples linearly.
    fn rank(&self, v: f32) -> f64 {
        let at = self.sorted.partition_point(|&s| s < v);
        let n = self.sorted.len();
        if at == 0 {
            return 0.0;
        }
        if at >= n {
            return 1.0;
        }
        let (low, high) = (self.sorted[at - 1], self.sorted[at]);
        let within = if high > low {
            f64::from((v - low) / (high - low))
        } else {
            0.0
        };
        // Fewer than 2^32 samples: the conversions are exact.
        ((at - 1) as f64 + within) / (n - 1) as f64
    }

    /// The noise value at the quantile `q` of the samples.
    pub(crate) fn value_at(&self, q: f64) -> f32 {
        let n = self.sorted.len();
        // 0 to n - 1: the conversion is exact after the clamp.
        let at = (q.clamp(0.0, 1.0) * (n - 1) as f64).round() as usize;
        self.sorted[at.min(n - 1)]
    }

    /// The height of a column whose noise is `v`.
    pub(crate) fn height(&self, v: f32) -> f64 {
        self.at(self.rank(v))
    }

    /// The height of a column whose noise is `v`, its quantile `kept` times its own: a coast's fall
    /// ([`crate::adventure::shapes::Coast`]).
    pub(crate) fn kept(&self, v: f32, kept: f64) -> f64 {
        self.at(kept * self.rank(v))
    }

    /// The data's height at the quantile `q`, between its rows linearly.
    fn at(&self, q: f64) -> f64 {
        let at = self.heights.partition_point(|&(p, _)| p < q).max(1);
        let ((q0, h0), (q1, h1)) = (
            self.heights[at - 1],
            self.heights[at.min(self.heights.len() - 1)],
        );
        if q1 <= q0 {
            return h1;
        }
        h0 + (h1 - h0) * ((q - q0) / (q1 - q0)).clamp(0.0, 1.0)
    }
}

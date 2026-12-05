//! The cave band of the Sugar Steppes and the Cupcake Canyon (survey-candy 1.5 and 4.4.3): one
//! flat void under the ground, its floor near y 77, its roof under the soil, never into it, in a
//! network of rooms and tunnels over about a third of the columns. A lens at its rim: within a
//! few blocks of the network's edge the floor rises and the roof comes down. No tunnels else.

use serde::Deserialize;

use super::heights::Noise;
use crate::adventure::shapes::toolbox::fbm::value_noise_grad;
use crate::worldgen::mix;

/// The salts of the band's noises (ours).
const ROOMS: u64 = 0xCA4E_0001;
const TUNNELS: u64 = 0xCA4E_0002;
const FLOOR: u64 = 0xCA4E_0003;

/// A path's band (a row's `params.caves`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Caves {
    /// Rooms where `rooms` runs over `level`.
    rooms: Noise,
    level: f64,
    /// Tunnels where `tunnels` lies within `width` of 0.
    tunnels: Noise,
    width: f64,
    /// The lens: full `edge` blocks in from the network's edge, `lead` blocks of it already at
    /// the edge.
    edge: f64,
    lead: f64,
    /// The floor: `floor + jitter` rounded, `rim` higher at the network's edge. Where the ground
    /// stands lower than the roof would (a sunken floor, a terrace under a riser) the roof stays
    /// under its soil and the band closes; beside it the band opens into the wall.
    floor: f64,
    jitter: Noise,
    rim: f64,
    /// The gap at full: `gap`, `rise` more a block of ground over `from`, at most `most`.
    gap: f64,
    from: f64,
    rise: f64,
    most: f64,
}

impl Caves {
    /// The band's lowest and highest air `y` under the block column `(x, z)`, its ground at
    /// `height` over `soil` cells of grass and dirt.
    pub(super) fn at(
        &self,
        seed: u64,
        x: i32,
        z: i32,
        height: i32,
        soil: i32,
    ) -> Option<(i32, i32)> {
        let lens = self.lens(seed, f64::from(x), f64::from(z))?;
        let h = f64::from(height);
        let jitter = self.jitter.at(seed, FLOOR, f64::from(x), f64::from(z));
        // Within a column's heights: the conversions are exact.
        let floor = (self.floor + jitter + (self.rim * (1.0 - lens)).round()).round() as i32;
        let gap = (self.gap + self.rise * (h - self.from).max(0.0)).min(self.most);
        let roof = (floor + 1 + (lens * gap).round() as i32).min(height - soil + 1);
        (roof - 1 > floor).then_some((floor + 1, roof - 1))
    }

    /// How far into the network the column lies, 0 at its edge to 1 from `edge` in; `None`
    /// outside it.
    fn lens(&self, seed: u64, x: f64, z: f64) -> Option<f64> {
        let (r, gr) = fbm_grad(mix(seed ^ ROOMS), x, z, &self.rooms);
        let (t, gt) = fbm_grad(mix(seed ^ TUNNELS), x, z, &self.tunnels);
        let room = (r > self.level).then(|| (r - self.level) / length(gr));
        let tunnel = (t.abs() < self.width).then(|| (self.width - t.abs()) / length(gt));
        let inside = room
            .into_iter()
            .chain(tunnel)
            .fold(None, |most: Option<f64>, e| {
                Some(most.map_or(e, |most| most.max(e)))
            })?;
        Some(((inside + self.lead) / self.edge).clamp(0.0, 1.0))
    }
}

fn length([gx, gz]: [f64; 2]) -> f64 {
    (gx * gx + gz * gz).sqrt()
}

/// [`Noise::at`] and its gradient per block: trvd's value noise
/// ([`crate::worldgen::value_noise`], the same value bit for bit) differentiated through its
/// quintic fade.
fn fbm_grad(seed: u64, x: f64, z: f64, noise: &Noise) -> (f64, [f64; 2]) {
    let (mut sum, mut grad, mut weight, mut total, mut wave) =
        (0.0, [0.0; 2], 1.0, 0.0, noise.wave);
    for octave in 0..noise.octaves {
        let (v, [gx, gz]) = value_noise_grad(seed, octave, x, z, wave);
        sum += weight * v;
        grad[0] += weight * gx;
        grad[1] += weight * gz;
        total += weight;
        weight *= 0.5;
        wave *= 0.5;
    }
    // As `Noise::at` takes it, so the band's edge is the noise's own.
    let scale = noise.amp / total;
    (
        noise.amp * (sum / total),
        [grad[0] * scale, grad[1] * scale],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adventure::shapes::toolbox::fbm::fbm_at;

    #[test]
    fn the_noise_and_its_gradient_are_the_ground_noises() {
        let noise = Noise {
            amp: 1.5,
            wave: 64.0,
            octaves: 3,
        };
        for (x, z) in [(0.0, 0.0), (-17.0, 310.0), (1234.0, -987.0)] {
            let (v, [gx, gz]) = fbm_grad(77, x, z, &noise);
            assert_eq!(v, 1.5 * fbm_at(77, x, z, 64.0, 3, 0.5), "the same value");
            let at = |x: f64, z: f64| fbm_grad(77, x, z, &noise).0;
            let h = 1e-4;
            let (nx, nz) = (
                (at(x + h, z) - at(x - h, z)) / (2.0 * h),
                (at(x, z + h) - at(x, z - h)) / (2.0 * h),
            );
            assert!(
                (gx - nx).abs() < 1e-6 && (gz - nz).abs() < 1e-6,
                "{gx} {nx} {gz} {nz}"
            );
        }
    }
}

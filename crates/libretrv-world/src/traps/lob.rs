//! An aimed trap's lob (FACT, exe 103-457): the ways to throw at a target that moves on
//! (`FUN_1408861f0`, with the Graphics Gems quartic and cubic of J. Schwarze, `FUN_14089d580` and
//! `FUN_14089d230`), and the test of a lob's path against the blocks (`FUN_1405a7410`,
//! `FUN_1405a7110`); a `ThrowTarget`'s pick among them (`FUN_1408865d0`),
//! and a mob's throw's.

use crate::ability_entities::sweep::first_block;
use crate::ability_entities::{STEP_SECONDS, distance, unit};
use crate::motion::Blocks;

/// How many steps of [`STEP_SECONDS`] the path test flies a lob, 3 s (FACT `FUN_1405a7110`).
const PATH_STEPS: u16 = 90;

/// Below this either way the solver takes a number for 0 (FACT `FUN_14089d580`).
const ZERO: f64 = 1e-9;

/// How near where its target will be a `ThrowTarget`'s lob must pass, √2 (FACT `FUN_140886900`:
/// a squared distance of 2).
const THROWN_NEAR: f32 = std::f32::consts::SQRT_2;

/// One of [`lobs`]: its time t, where the target will be then, and the way to throw, one block
/// long.
pub(crate) type Lob = (f32, [f32; 3], [f32; 3]);

/// The lobs at `speed` under `gravity` from `from` that meet a target aimed at `aim` and moving at
/// `velocity`, in the solver's order: one for each time t ≥ 0 at which
/// |aim + v t − from + ½ |g| t² up| is s t.
pub(crate) fn lobs(
    from: [f32; 3],
    aim: [f32; 3],
    velocity: [f32; 3],
    speed: f32,
    gravity: f32,
) -> Vec<Lob> {
    let g = gravity.abs();
    let d = [0, 1, 2].map(|k| aim[k] - from[k]);
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let polynomial = [
        dot(d, d),
        2.0 * dot(d, velocity),
        dot(velocity, velocity) + g * d[1] - speed * speed,
        g * velocity[1],
        g * g / 4.0,
    ];
    let mut times: Vec<f32> = Vec::new();
    let mut lobs = Vec::new();
    for t in quartic(polynomial.map(f64::from))
        .into_iter()
        .map(|t| t as f32)
    {
        // Once a time, none before the throw (a NaN neither).
        if t.is_nan() || t < 0.0 || times.contains(&t) {
            continue;
        }
        times.push(t);
        let there = [0, 1, 2].map(|k| aim[k] + velocity[k] * t);
        let lift = [0.0, g * t * t / 2.0, 0.0];
        let way = unit([0, 1, 2].map(|k| there[k] + lift[k] - from[k]));
        lobs.extend(way.map(|way| (t, there, way)));
    }
    lobs
}

/// The velocity at `speed` from `from` straight at a target aimed at `aim` and moving at
/// `velocity`, where it will be when the shot gets there: the time t > 0 at which
/// |aim − from + v t| = s t, or at `aim` when it outruns the shot (FACT `FUN_1408860d0`, a flat
/// aimed trap's shot); in a cave (`closing`) a target faster than the shot is met too while it
/// closes in, the earlier root (OBSERVED on the cave turrets, gap-2-3); `None` with `from` at
/// `aim`.
pub(crate) fn lead(
    from: [f32; 3],
    aim: [f32; 3],
    velocity: [f32; 3],
    (speed, closing): (f32, bool),
) -> Option<[f32; 3]> {
    let d = [0, 1, 2].map(|k| aim[k] - from[k]);
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (a, b) = (speed * speed - dot(velocity, velocity), dot(d, velocity));
    let t = if a > 0.0 {
        (b + (b * b + a * dot(d, d)).sqrt()) / a
    } else if !closing {
        0.0
    } else if a < 0.0 {
        // Two roots of one sign: this the earlier when they are ≥ 0.
        let disc = b * b + a * dot(d, d);
        let t = (b + disc.max(0.0).sqrt()) / a;
        if disc >= 0.0 && t >= 0.0 { t } else { 0.0 }
    } else if b < 0.0 {
        -dot(d, d) / (2.0 * b)
    } else {
        0.0
    };
    let way = unit([0, 1, 2].map(|k| d[k] + velocity[k] * t))?;
    Some(way.map(|k| k * speed))
}

/// The lob of `lobs` from `from` at `speed` under `gravity` that a `ThrowTarget`'s rule `arc`
/// takes over `blocks` (FACT `FUN_1408865d0`): 1 the soonest, 2 of two or more the latest, when
/// its path passes within √2 of where its target will be; else none.
pub(crate) fn pick(
    blocks: &Blocks<'_>,
    from: [f32; 3],
    lobs: &[Lob],
    (speed, gravity): (f32, f32),
    arc: i64,
) -> Option<Lob> {
    let by_time = lobs.iter().copied();
    let taken = match arc {
        1 => by_time.min_by(|a, b| a.0.total_cmp(&b.0)),
        2 if lobs.len() > 1 => by_time.max_by(|a, b| a.0.total_cmp(&b.0)),
        _ => None,
    }?;
    let (_, there, way) = taken;
    let velocity = way.map(|k| k * speed);
    reaches(blocks, (from, velocity, gravity), there, THROWN_NEAR).then_some(taken)
}

/// Whether `lobs` from `from` at `speed` under `gravity` hold one that the arc rule `arc` takes
/// over `blocks`, as a `Throw` gate asks (FACT `FUN_1408865d0`): any clear one for 0, else
/// [`pick`]'s.
pub(crate) fn finds(
    blocks: &Blocks<'_>,
    from: [f32; 3],
    lobs: &[Lob],
    ways: (f32, f32),
    arc: i64,
) -> bool {
    match arc {
        0 => cycled(blocks, from, lobs, ways, 0.0).is_some(),
        arc => pick(blocks, from, lobs, ways, arc).is_some(),
    }
}

/// The lob of `lobs` from `from` at `speed` under `gravity` that the arc rule 0 takes over
/// `blocks` (FACT `FUN_1408865d0`): from the one the share `roll` of them picks, in a cycle, the
/// last whose path passes within √2 of where its target will be; else none.
pub(crate) fn cycled(
    blocks: &Blocks<'_>,
    from: [f32; 3],
    lobs: &[Lob],
    (speed, gravity): (f32, f32),
    roll: f32,
) -> Option<Lob> {
    let clear = |(_, there, way): &Lob| {
        let velocity = way.map(|k| k * speed);
        reaches(blocks, (from, velocity, gravity), *there, THROWN_NEAR)
    };
    let start = (roll * lobs.len() as f32) as usize;
    let turn = (0..lobs.len()).map(|k| lobs[(start + k) % lobs.len()]);
    turn.rev().find(clear)
}

/// Whether the lob of `velocity` under `gravity` from `from` passes within `near` of `there`: the
/// start of every other step of its path and the point where a block bullets meet stops it, the
/// steps as a flight's (`Flight::at`), meeting blocks alone.
pub(super) fn reaches(
    blocks: &Blocks<'_>,
    (from, velocity, gravity): ([f32; 3], [f32; 3], f32),
    there: [f32; 3],
    near: f32,
) -> bool {
    let at = |step: u16| {
        let t = f32::from(step) * STEP_SECONDS;
        let fall = 0.5 * gravity * t * (t + STEP_SECONDS);
        [
            from[0] + velocity[0] * t,
            from[1] + velocity[1] * t + fall,
            from[2] + velocity[2] * t,
        ]
    };
    let close = |point: [f32; 3]| distance(point, there) <= near;
    for step in 0..PATH_STEPS {
        let (start, end) = (at(step), at(step + 1));
        if step % 2 == 0 && close(start) {
            return true;
        }
        if let Some((stop, _)) = first_block(start, end, blocks) {
            return close(stop);
        }
    }
    false
}

/// The real roots of c₄x⁴ + c₃x³ + c₂x² + c₁x + c₀ as the exe's solver gives them, by its resolvent
/// cubic's first root and two quadrics.
fn quartic([c0, c1, c2, c3, c4]: [f64; 5]) -> Vec<f64> {
    let [a, b, c, d] = [c3, c2, c1, c0].map(|k| k / c4);
    // x = y − a/4: y⁴ + p y² + q y + r.
    let sq = a * a;
    let p = -3.0 / 8.0 * sq + b;
    let q = sq * a / 8.0 - a * b / 2.0 + c;
    let r = -3.0 / 256.0 * sq * sq + sq * b / 16.0 - a * c / 4.0 + d;
    let roots = if zero(r) {
        let mut roots = cubic([q, p, 0.0, 1.0]);
        roots.push(0.0);
        roots
    } else {
        let Some(&z) = cubic([r * p / 2.0 - q * q / 8.0, -r, -p / 2.0, 1.0]).first() else {
            return Vec::new();
        };
        let (Some(u), Some(v)) = (root(z * z - r), root(2.0 * z - p)) else {
            return Vec::new();
        };
        let mut roots = quadric(if q < 0.0 { -v } else { v }, z - u);
        roots.extend(quadric(if q < 0.0 { v } else { -v }, z + u));
        roots
    };
    roots.into_iter().map(|x| x - a / 4.0).collect()
}

/// The real roots of c₃x³ + c₂x² + c₁x + c₀ as the exe's solver gives them: with three, the
/// largest first.
fn cubic([c0, c1, c2, c3]: [f64; 4]) -> Vec<f64> {
    let [a, b, c] = [c2, c1, c0].map(|k| k / c3);
    // x = y − a/3: y³ + 3p y + 2q.
    let sq = a * a;
    let p = (b - sq / 3.0) / 3.0;
    let q = (2.0 / 27.0 * a * sq - a * b / 3.0 + c) / 2.0;
    let cube = p * p * p;
    let d = q * q + cube;
    let roots = if zero(d) {
        if zero(q) {
            vec![0.0]
        } else {
            let u = (-q).cbrt();
            vec![2.0 * u, -u]
        }
    } else if d < 0.0 {
        let phi = (-q / (-cube).sqrt()).acos() / 3.0;
        let t = 2.0 * (-p).sqrt();
        // π/3 as the exe holds it, a float widened.
        let third = f64::from(std::f32::consts::FRAC_PI_3);
        vec![
            t * phi.cos(),
            -t * (phi + third).cos(),
            -t * (phi - third).cos(),
        ]
    } else {
        let s = d.sqrt();
        vec![(s - q).cbrt() - (s + q).cbrt()]
    };
    roots.into_iter().map(|x| x - a / 3.0).collect()
}

/// The real roots of x² + b x + c, the larger first.
fn quadric(b: f64, c: f64) -> Vec<f64> {
    let p = b / 2.0;
    let d = p * p - c;
    if zero(d) {
        vec![-p]
    } else if d < 0.0 {
        Vec::new()
    } else {
        vec![d.sqrt() - p, -d.sqrt() - p]
    }
}

/// √x, with 0 for what the solver takes for 0; `None` below that.
fn root(x: f64) -> Option<f64> {
    if zero(x) {
        Some(0.0)
    } else {
        (x > 0.0).then(|| x.sqrt())
    }
}

/// Whether the solver takes `x` for 0.
fn zero(x: f64) -> bool {
    -ZERO < x && x < ZERO
}

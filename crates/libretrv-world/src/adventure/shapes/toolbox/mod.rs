//! What more than one family's shapes use: lattices of stamps, border distances, value-noise
//! octaves and deterministic transcendentals in `f64` and `f32`. It also holds the exe's noise
//! nodes, the soil tree, the 3:0 hex-border wedge, Worley cells and contour distances. Then a
//! noise mapped onto height quantiles, an adventure2 family's own sea, and the flood grounds'
//! shared rules. Those are the bedrock's top, the border band, the world's floor and the noisy
//! caps.

pub(crate) mod band;
pub(crate) mod bedrock;
pub(crate) mod borders;
pub(crate) mod caps;
pub(crate) mod contour;
pub(crate) mod detmath;
pub(crate) mod detmath32;
pub(crate) mod fbm;
pub(crate) mod floor;
pub(crate) mod lattice;
pub(crate) mod noise;
pub(crate) mod quantiles;
pub(crate) mod sea;
pub(crate) mod soil;
pub(crate) mod wedge;
pub(crate) mod worley;

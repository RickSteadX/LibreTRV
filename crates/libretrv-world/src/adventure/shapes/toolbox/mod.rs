//! What more than one family's shapes use (design wg2 3.14): lattices of stamps, border distances,
//! value-noise octaves, deterministic transcendentals in `f64` and `f32`, the exe's noise nodes,
//! the soil tree, the 3:0 hex-border wedge, Worley cells, contour distances, a noise mapped onto
//! height quantiles and an adventure2 family's own sea.

pub(crate) mod borders;
pub(crate) mod contour;
pub(crate) mod detmath;
pub(crate) mod detmath32;
pub(crate) mod fbm;
pub(crate) mod lattice;
pub(crate) mod noise;
pub(crate) mod quantiles;
pub(crate) mod sea;
pub(crate) mod soil;
pub(crate) mod wedge;
pub(crate) mod worley;

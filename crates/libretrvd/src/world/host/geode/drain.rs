//! The drain's frames (G2b; `libretrv_world::geode::drain` keeps the battery): its takes go out as
//! the explorer's `SetHealthLocal` ([`super::explorer::frames`]), and its tier frame's own 0x37C
//! {f0 new, f1 old} as the last part of an own update ([`tiers`]).

use libretrv_entity::{Body, BuildError, Val};

/// The G.A.S. battery's tiers, index 446 (OBSERVED `00 04 10 02 1e` for {2, 1}, gap-1-1 §3).
const TIERS: u64 = 0x37C;

/// The body of own 0x37C with `tier`, its f0 and f1.
///
/// # Errors
///
/// [`BuildError`] when the body does not fit the client's class, a bug here.
pub(super) fn tiers([new, old]: [i64; 2]) -> Result<Body, BuildError> {
    let mut body = Body::new(TIERS)?;
    body.set(0, Val::Int(new))?.set(1, Val::Int(old))?;
    Ok(body)
}

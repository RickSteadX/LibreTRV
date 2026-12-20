//! A player's counters: the player's own entity's 0x1F2. f0 is an array of its values indexed
//! by `KPlayerMetric`, as long as the enum. The client resizes it to that at construction and
//! after a read: 147 in 103-457, 149 in 103-475. From it the client works out its badges'
//! progress and its statistics. f1, per class, is left empty (its index meaning unknown).

use libretrv_entity::{Body, BuildError, Delta, Obj, Val};

/// The own entity's counters (component 0x1F2, index 249).
pub const METRICS_COMPONENT: u64 = 0x1F2;
/// The own entity's dragon souls (component 0x258, index 300).
pub const SOULS_COMPONENT: u64 = 0x258;

/// The own entity's 0x1F2 at its entry: `values`, by metric.
pub fn metrics_body(values: &[i64]) -> Result<Body, BuildError> {
    let mut body = Body::new(METRICS_COMPONENT)?;
    body.set(0, Val::List(values.iter().copied().map(Val::Int).collect()))?;
    Ok(body)
}

/// The own entity's 0x1F2 delta setting each `(metric, value)` of `changed` in an array of
/// `count` (one-index deltas of f0).
pub fn metrics_delta(count: usize, changed: &[(usize, i64)]) -> Result<Delta, BuildError> {
    let mut delta = Delta::new(METRICS_COMPONENT)?;
    for &(metric, value) in changed {
        delta.set_index(0, count as u64, metric as u64, Val::Int(value))?;
    }
    Ok(delta)
}

/// The own entity's 0x258 at its entry: `souls`, `(dragon, souls)`.
pub fn souls_body(souls: &[(u64, i64)]) -> Result<Body, BuildError> {
    let mut body = Body::new(SOULS_COMPONENT)?;
    body.set(0, Val::Map(souls.iter().map(soul).collect()))?;
    Ok(body)
}

/// The own entity's 0x258 delta adding each `(dragon, souls)` of `changed` to a map that holds
/// `count` dragons after it (an op-1 add per dragon), removing a dragon of 0 souls.
pub fn souls_delta(count: usize, changed: &[(u64, i64)]) -> Result<Delta, BuildError> {
    let mut delta = Delta::new(SOULS_COMPONENT)?;
    for change in changed {
        match change {
            (dragon, 0) => delta.remove_entry(0, *dragon)?,
            _ => delta.insert_entry(0, change.0, soul(change).1)?,
        };
    }
    delta.map_count(0, count as u64)?;
    Ok(delta)
}

fn soul(&(dragon, souls): &(u64, i64)) -> (u64, Val) {
    (dragon, Val::Obj(Obj::new().with(0, Val::Int(souls))))
}

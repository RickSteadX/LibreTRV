//! A jump thruster's component, 0x35E (index 431): what the Geode suit's Rocket Boots
//! (`abilities/discovery/jump_thruster`) spend while they thrust.

use crate::binfab::{self, Value};

/// The jump thruster component (wire 0x35E, registry index 431).
pub const THRUSTER_COMPONENT: u64 = 0x35E;

/// What a thruster spends ([`thruster`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Thruster {
    /// Section 1 field 5: the N-Charge a second of thrust (the exe's default 0 where it is
    /// absent).
    pub energy_per_second: f32,
}

/// The thruster of an item prefab (a whole `.binfab` entity file): its 0x35E's section 1. `None`
/// when the prefab does not parse or has no 0x35E.
#[must_use]
pub fn thruster(prefab: &[u8]) -> Option<Thruster> {
    let entity = binfab::parse_entity(prefab).ok()?;
    let body = entity.component(THRUSTER_COMPONENT)?;
    let doc = binfab::parse_sections(body);
    let own = doc.sections.get(1);
    let energy_per_second = own
        .and_then(|section| section.get(5))
        .and_then(Value::as_f32)
        .unwrap_or(0.0);
    Some(Thruster { energy_per_second })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Install;

    #[test]
    fn rocket_boots_18_per_second() {
        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            return;
        };
        let install = Install::open(root).unwrap();
        let prefab = install
            .read("prefabs/abilities/discovery/jump_thruster.binfab")
            .unwrap();
        // Build 475: 0x35E s1 f5 18.0.
        let read = thruster(&prefab).unwrap();
        assert!((read.energy_per_second - 18.0).abs() < 1e-6, "{read:?}");
        // An item without one has none.
        let omni = install
            .read("prefabs/abilities/discovery/omni_tool.binfab")
            .unwrap();
        assert_eq!(thruster(&omni), None);
    }
}

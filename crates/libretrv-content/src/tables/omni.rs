//! The omni tool's component, 0x36A (index 437): what the Geode suit's mining beam
//! (`abilities/discovery/omni_tool`) does to blocks, how far it reaches and what a pulse costs.
//!
//! FACT, the 475 install: section 1 f0 is its `DamageParameters` (f2 power 250, f11 type 3, f12
//! factor 1.5, f31 0), f1 the range 4.5, f8 the use cost 2, f9 the pulse interval 0.25 and f10 its
//! `KShape` (f1 the radius 0.45); target/agents/notes/geodes/gap-1-7.md §1.

use crate::binfab::{self, Value};

use super::BlockAttack;

/// The omni tool component (wire 0x36A, registry index 437; FACT exe.md §7.2).
pub const OMNI_COMPONENT: u64 = 0x36A;

/// What the omni tool does ([`omni`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Omni {
    /// Section 1 f0: its hit on blocks (power, flat damage, the Mining factor, the damage type).
    pub attack: BlockAttack,
    /// Section 1 f1: its range.
    pub max_range: f32,
    /// Section 1 f8: the N-Charge a pulse that hits costs.
    pub use_cost: f32,
    /// Section 1 f9: the pulse interval, in seconds.
    pub interval: f32,
    /// Section 1 f10 f1: the radius of its shape round the hit point.
    pub radius: f32,
}

/// The omni tool of an item prefab (a whole `.binfab` entity file): its 0x36A's section 1. `None`
/// when the prefab does not parse, has no 0x36A or its hit has no power.
#[must_use]
pub fn omni(prefab: &[u8]) -> Option<Omni> {
    let entity = binfab::parse_entity(prefab).ok()?;
    let doc = binfab::parse_sections(entity.component(OMNI_COMPONENT)?);
    let own = doc.sections.get(1)?;
    let float = |field| own.get(field).and_then(Value::as_f32);
    let attack = super::attacks::block_attack_of(own.get(0)?.as_object()?)?;
    let shape = own.get(10).and_then(Value::as_object);
    Some(Omni {
        attack,
        max_range: float(1).unwrap_or(0.0),
        use_cost: float(8).unwrap_or(0.0),
        interval: float(9).unwrap_or(0.0),
        radius: shape
            .and_then(|shape| shape.get(1))
            .and_then(Value::as_f32)
            .unwrap_or(0.0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Install;

    #[test]
    fn the_installs_omni_tool_mines_at_power_250() {
        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            return;
        };
        let install = Install::open(root).unwrap();
        let prefab = install
            .read("prefabs/abilities/discovery/omni_tool.binfab")
            .unwrap();
        let read = omni(&prefab).unwrap();
        assert_eq!((read.attack.power, read.attack.damage), (250, 0));
        assert_eq!(read.attack.mining_factor, Some(1.5));
        assert_eq!(read.attack.hit(115.0), 17);
        let shape = [read.max_range, read.use_cost, read.interval, read.radius];
        assert_eq!(shape, [4.5, 2.0, 0.25, 0.45]);
    }
}

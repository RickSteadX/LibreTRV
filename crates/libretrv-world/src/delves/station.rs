//! The ready station, the portal, tier start, the depth cap and laggards (D4).
//!
//! D0b declares this unit's contracts: [`StationPart`], the devices' states and [`spawn`], filled
//! by D4.

use super::devices::DeviceKind;
use super::types::SpawnRecord;

/// The station's components on the wire (0x3BE, the portalservice 0xAC, the own 0x37C), D4's to
/// fill.
#[derive(Debug, Clone, PartialEq)]
pub enum StationPart {}

/// The ready station's state (D4's).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StationState {}

/// The next-tier portal's state (D4's).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PortalState {}

/// The depth cap's sign's state (D4's).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SignState {}

/// The spawn of the device of `kind` that tier `n`'s lair stands at `spot` (the ready station, or
/// the depth cap's sign): D4 fills it from its data; D3b calls it in the boss-death frame. The
/// stub (D0b) gives the bare asset-form spawn of the kind's prefab at `spot`.
#[must_use]
pub fn spawn(n: u32, spot: [f32; 3], kind: DeviceKind) -> SpawnRecord {
    SpawnRecord::bare(Some(kind), kind.prefab().unwrap_or_default(), n, spot)
}

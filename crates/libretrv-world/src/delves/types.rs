//! Delve contracts shared by every unit: tier regions, phases and spawn records (D0b).

use super::devices::DeviceKind;
use super::events::Part;

/// A tier's region's width along x in blocks: tier n's columns lie at x in [832 n, 832 (n + 1))
/// (plan §1.2; OBSERVED the tier origins 0, 832, 1664, exe.md f20).
pub const REGION_WIDTH: f32 = 832.0;

/// The tier region holding `x`, floor(x / 832): 0 west of the first tier's origin too.
#[must_use]
pub fn region_of(x: f32) -> u32 {
    // `as` saturates: a region past u32 is far outside a delve's bounds.
    (x / REGION_WIDTH).floor().max(0.0) as u32
}

/// A tier's phase, in the order of its requirement tree (exe.md "Objectives": setall,
/// interphasepostpath, bossphase, interphasepostbosscontinue or interphasepostbossstopped).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Phase {
    /// The path: its objectives (`setall`), f16 on.
    #[default]
    Path,
    /// The path is done; the lair waits (`interphasepostpath`).
    PostPath,
    /// The boss fight (`bossphase`), f15 on.
    Boss,
    /// The boss is dead; the ready station waits (`interphasepostbosscontinue`).
    Continue,
    /// The tier timed out; the run is over (`interphasepostbossstopped`).
    Stopped,
}

/// How an entity's spawn goes out (gap-1-2 §1-§3; plan D0b).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SpawnForm {
    /// The asset-path form, for an entity with a prefab created while the player sees it:
    /// `WORLD_SPAWN_ENTITY` f2 the prefab, f1 a component delta over it.
    Asset,
    /// The full form, for everything else (no prefab, already standing when it came into view,
    /// every re-send): f1 the whole entity, its kind byte first. The column view sends it as the
    /// woken (create) form, its defaults left out (D9; gap-2-9 §5.1).
    Full {
        /// The entity kind on the wire (39 a device, 44 an NPC, 46 a drop; OBSERVED).
        kind: u8,
    },
    /// The full form as the column view sends an awake column's entity (D9; gap-2-9 §5.1, §5.3):
    /// [`SpawnForm::Full`] with the awake-only fields, 0x00 f1 FLT_MAX and those its owner's parts
    /// add.
    Awake {
        /// The entity kind on the wire, as [`SpawnForm::Full`]'s.
        kind: u8,
    },
}

/// One spawn a unit asks for (plan §1.7, D0b): what it is, where, in which form, and the parts
/// its components carry over the prefab's. The caller draws its id ([`crate::EntityIds`]).
#[derive(Debug, Clone, PartialEq)]
pub struct SpawnRecord {
    /// The device kind it spawns, for a device; `None` for a mob or a drop.
    pub kind: Option<DeviceKind>,
    /// The prefab path, as `WORLD_SPAWN_ENTITY` f2 names it; empty for none (the controller).
    pub prefab: String,
    /// The tier.
    pub tier: u32,
    /// Where it stands (0x2E f0).
    pub at: [f32; 3],
    /// Its yaw in degrees (0x2E f6), `None` for the prefab's.
    pub yaw: Option<f32>,
    /// Its form.
    pub form: SpawnForm,
    /// Its components' parts, in wire order, each its group's.
    pub parts: Vec<Part>,
}

impl SpawnRecord {
    /// The bare asset-form spawn of `prefab` at `at` in tier `tier`: its transform alone.
    #[must_use]
    pub fn bare(
        kind: Option<DeviceKind>,
        prefab: impl Into<String>,
        tier: u32,
        at: [f32; 3],
    ) -> Self {
        Self {
            kind,
            prefab: prefab.into(),
            tier,
            at,
            yaw: None,
            form: SpawnForm::Asset,
            parts: Vec::new(),
        }
    }
}

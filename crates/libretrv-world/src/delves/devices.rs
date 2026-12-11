//! `DelveDevice`: every delve device kind as a `Prop`, and each kind's state (D0b; plan §1.3).
//!
//! A device lives in the entity stores as a prop ([`Prop::Delve`] with its [`DeviceKind`] on the
//! prop store) and its [`DelveDevice`] record on the device store beside it, which
//! `Entities::despawn` clears with the rest. Each kind's state type is declared
//! in its owning unit's module, empty until that unit fills it; the NPCs (the discovery and
//! cannot-advance ones) are mobs, not devices.
//!
//! [`Prop::Delve`]: crate::dungeon_runs::Prop::Delve

use crate::dungeon_runs::{Prop, RunKey, RunProp};
use crate::entities::Birth;
use crate::events::EntityId;
use crate::instance::Instance;

/// A delve device's kind (plan §1.3; the rows of gap-1-2 §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DeviceKind {
    /// The lair's quest controller, a no-prefab kind-39 entity (C1; D3b).
    Controller,
    /// Trigger #1, full form, dead a moment after it is sent (C2; D3b).
    Trigger1,
    /// Trigger #2, whose hit starts the boss phase (C3; D3b).
    Trigger2,
    /// A tier's checkpoint (D2; D3a).
    Checkpoint,
    /// A monolith (D3; D3a).
    Monolith,
    /// The ready station, `readychecker_interactable` (L5; D4).
    Station,
    /// The next-tier portal (L6; D4).
    Portal,
    /// A deltalith, a modifier's device (D1; D5b).
    Deltalith,
    /// A lair chest, the standard one or the heavy one (L1, L2; D6a).
    Chest {
        /// The heavy chest (`chest_delve_lootlevel_0N`), else the standard one.
        heavy: bool,
    },
    /// The vault tier's Shadowy Soul Vault (L3; D6a).
    ShadowChest,
    /// The vault's key drop (L4; D6a).
    KeyLoot,
    /// The vault tier's storage chest, the player's own storage's (L10; D6a).
    PersonalChest,
    /// The vault tier's shadow key station (L11; D6a).
    ShadowkeyStation,
    /// The lair's armor forge (L7; D10).
    Armorforge,
    /// The lair's deconstructor (L8; D10).
    Deconstructor,
    /// The depth cap's sign (L12; D4).
    CannotAdvanceSign,
    /// A castle plugin's crafting station (D1c's objects, [`super::objects`]).
    PluginStation,
    /// A castle plugin's small chest, which pays as a dungeon chest ([`super::objects`]).
    PluginChest,
}

impl DeviceKind {
    /// Every kind (a chest's two).
    pub const ALL: [Self; 19] = [
        Self::Controller,
        Self::Trigger1,
        Self::Trigger2,
        Self::Checkpoint,
        Self::Monolith,
        Self::Station,
        Self::Portal,
        Self::Deltalith,
        Self::Chest { heavy: false },
        Self::Chest { heavy: true },
        Self::ShadowChest,
        Self::KeyLoot,
        Self::PersonalChest,
        Self::ShadowkeyStation,
        Self::Armorforge,
        Self::Deconstructor,
        Self::CannotAdvanceSign,
        Self::PluginStation,
        Self::PluginChest,
    ];

    /// Whether hits break it: a lair chest (3 hits standard, 5 heavy, OBSERVED gap-1-2 §5; its
    /// hits its prefab's), a plugin's chest.
    #[must_use]
    pub const fn breaks(self) -> bool {
        matches!(self, Self::Chest { .. } | Self::PluginChest)
    }

    /// Whether the world host's station code serves its use, not the delve's (D10): the storage
    /// chest's window, the shadowkey station's, the deconstructor's and a plugin's station's, the
    /// armor forge's store.
    #[must_use]
    pub const fn hosted(self) -> bool {
        matches!(
            self,
            Self::PersonalChest
                | Self::ShadowkeyStation
                | Self::Armorforge
                | Self::Deconstructor
                | Self::PluginStation
        )
    }

    /// Whether it is a reward its players take: a lair chest, the vault or its key, a plugin's
    /// chest.
    #[must_use]
    pub const fn is_reward(self) -> bool {
        matches!(
            self,
            Self::Chest { .. } | Self::ShadowChest | Self::KeyLoot | Self::PluginChest
        )
    }

    /// The prefab the official server spawned for the kind, where one prefab serves every tier
    /// (OBSERVED, gap-1-2 §5): `None` for the controller, which has none, and for the kinds whose
    /// prefab its owner picks (a deltalith's modifier, a chest's depth band, a plugin's object).
    #[must_use]
    pub const fn prefab(self) -> Option<&'static str> {
        match self {
            Self::Trigger1 | Self::Trigger2 => Some("quest_assault_trigger_delve"),
            Self::Checkpoint => Some("placeable/deco/delve/checkpoint_interactable"),
            Self::Monolith => Some("placeable/deco/delve/monolith_interactable"),
            Self::Station => Some("placeable/deco/delve/readychecker_interactable"),
            Self::Portal => Some("portal_delvenexttier"),
            Self::ShadowChest => Some("gameplay/chest_delve_shadow"),
            Self::KeyLoot => Some("item/key/delvekey_01_shadow_loot"),
            Self::PersonalChest => Some("placeable/chest_personal_basic_interactive"),
            Self::ShadowkeyStation => Some("placeable/crafting/shadowtower_shadowkey_interactive"),
            Self::Armorforge => Some("placeable/armorforge_interactive"),
            Self::Deconstructor => Some("placeable/crafting/deconstructor_interactive"),
            Self::CannotAdvanceSign => Some("placeable/deco/delve/cannotadvance_sign"),
            Self::Controller
            | Self::Deltalith
            | Self::Chest { .. }
            | Self::PluginStation
            | Self::PluginChest => None,
        }
    }
}

/// A delve device's record on the device store (plan §1.3): its kind, its prefab (empty for the
/// controller), its tier, its facing and its state.
#[derive(Debug, Clone, PartialEq)]
pub struct DelveDevice {
    /// What it is.
    pub kind: DeviceKind,
    /// Its prefab path, as `WORLD_SPAWN_ENTITY` f2 names it (no `prefabs/`, no `.binfab`).
    pub prefab: String,
    /// Its tier n.
    pub tier: u32,
    /// Its yaw in degrees (0x2E f6), `None` for the prefab's: what the column view's sends carry
    /// and turn it by before a woken one (D9; gap-2-9 §5.2).
    pub yaw: Option<f32>,
    /// Its kind's state, its owner's.
    pub state: DeviceState,
}

impl DelveDevice {
    /// A device of `kind` with `prefab` in tier `tier`, facing as its prefab, its kind's state at
    /// its default.
    #[must_use]
    pub fn new(kind: DeviceKind, prefab: impl Into<String>, tier: u32) -> Self {
        Self {
            kind,
            prefab: prefab.into(),
            tier,
            yaw: None,
            state: DeviceState::of(kind),
        }
    }

    /// The same device turned by `yaw` degrees (OBSERVED 180 on deltaliths, checkpoints and
    /// trigger #1, gap-2-9 §5.2).
    #[must_use]
    pub fn facing(mut self, yaw: f32) -> Self {
        self.yaw = Some(yaw);
        self
    }

    /// Its prop store entry: [`Prop::Delve`] of its kind in its tier's run.
    #[must_use]
    pub(crate) fn run_prop(&self) -> RunProp {
        RunProp {
            prop: Prop::Delve(self.kind),
            run: RunKey::Delve { tier: self.tier },
            partner: None,
        }
    }
}

/// A device's state, one variant per kind, each its owning unit's type.
#[derive(Debug, Clone, PartialEq)]
pub enum DeviceState {
    /// D3b.
    Controller(super::lair::ControllerState),
    /// D3b.
    Trigger1(super::lair::TriggerState),
    /// D3b.
    Trigger2(super::lair::TriggerState),
    /// D3a.
    Checkpoint(super::checkpoint::CheckpointState),
    /// D3a.
    Monolith(super::monolith::MonolithState),
    /// D4.
    Station(super::station::StationState),
    /// D4.
    Portal(super::station::PortalState),
    /// D5b.
    Deltalith(super::mods::DeltalithState),
    /// D6a.
    Chest(super::chests::ChestState),
    /// D6a.
    ShadowChest(super::vault::ShadowChestState),
    /// D6a.
    KeyLoot(super::chests::KeyLootState),
    /// D6a.
    PersonalChest(super::vault::PersonalChestState),
    /// D6a.
    ShadowkeyStation(super::vault::ShadowkeyState),
    /// D10.
    Armorforge(ArmorforgeState),
    /// D10.
    Deconstructor(DeconstructorState),
    /// D4.
    CannotAdvanceSign(super::station::SignState),
    /// A plugin's object, either kind.
    Plugin(super::objects::PluginState),
}

impl DeviceState {
    /// The default state of a device of `kind`.
    #[must_use]
    pub fn of(kind: DeviceKind) -> Self {
        match kind {
            DeviceKind::Controller => Self::Controller(Default::default()),
            DeviceKind::Trigger1 => Self::Trigger1(Default::default()),
            DeviceKind::Trigger2 => Self::Trigger2(Default::default()),
            DeviceKind::Checkpoint => Self::Checkpoint(Default::default()),
            DeviceKind::Monolith => Self::Monolith(Default::default()),
            DeviceKind::Station => Self::Station(Default::default()),
            DeviceKind::Portal => Self::Portal(Default::default()),
            DeviceKind::Deltalith => Self::Deltalith(Default::default()),
            DeviceKind::Chest { .. } => Self::Chest(Default::default()),
            DeviceKind::ShadowChest => Self::ShadowChest(Default::default()),
            DeviceKind::KeyLoot => Self::KeyLoot(Default::default()),
            DeviceKind::PersonalChest => Self::PersonalChest(Default::default()),
            DeviceKind::ShadowkeyStation => Self::ShadowkeyStation(Default::default()),
            DeviceKind::Armorforge => Self::Armorforge(Default::default()),
            DeviceKind::Deconstructor => Self::Deconstructor(Default::default()),
            DeviceKind::CannotAdvanceSign => Self::CannotAdvanceSign(Default::default()),
            DeviceKind::PluginStation | DeviceKind::PluginChest => Self::Plugin(Default::default()),
        }
    }
}

/// The armor forge's state (D10's; D10 has no world module of its own, so it lives here).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ArmorforgeState {}

/// The deconstructor's state (D10's, as [`ArmorforgeState`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DeconstructorState {}

impl Instance {
    /// The delve device `device` comes into being at `at` under `id`, drawn by the caller, telling
    /// nobody: a prop of its kind in its tier's run (`Birth::Prop`), its prefab its record's,
    /// with `vitals` (hits, loss a hit) where hits break it, and its record on the device store.
    /// The column view sends it as its column comes into a player's view (D9, `instance::sight`);
    /// one made where players see it goes to them at once by [`Instance::show_created`].
    pub fn spawn_device(
        &mut self,
        id: EntityId,
        device: DelveDevice,
        at: [f32; 3],
        vitals: Option<(f64, f64)>,
    ) {
        let content = std::sync::Arc::clone(self.content());
        let prefab = content.prefabs.get(&device.prefab);
        let birth = Birth::Prop {
            prefab,
            prop: device.run_prop(),
            at,
            vitals,
        };
        self.sim.ents.spawn(id, birth);
        self.sim.ents.device.insert(id, device);
    }

    /// The delve device `id` and where it stands, while it stands: its prefab names it to the
    /// objectives (trvd's `interacted`) and the host's stations serve it (D10).
    #[must_use]
    pub fn delve_device(&self, id: EntityId) -> Option<(&DelveDevice, [f32; 3])> {
        let device = self.sim.ents.device.get(&id)?;
        Some((device, self.sim.ents.place.get(&id)?.at))
    }

    /// The delve devices standing, in id order.
    pub fn devices(&self) -> impl Iterator<Item = (EntityId, &DelveDevice)> {
        self.sim
            .ents
            .device
            .iter()
            .map(|(&id, device)| (id, device))
    }
}

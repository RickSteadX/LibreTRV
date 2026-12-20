//! The wire ids of the components trvd, libretrv-client and libretrv-tools name, in one place.

/// The player entity's own sections (entity kind 0; type 0 is not a registered component, and
/// other kinds have their own): type 0 is an entity's reflected fields.
pub const ENTITY: u64 = 0x00;
/// Health: f22 the current health, f5 the current energy.
pub const HEALTH: u64 = 0x02;
/// Rigid body (collision shape and physics): f11 the collision mask, f12 the collision group.
pub const RIGID_BODY: u64 = 0x0A;
/// Team (allegiance): f1 the team or faction; a mob's bullet carries its shooter in f0 and team 2
/// in f1.
pub const TEAM: u64 = 0x0C;
/// Stats: f0 the base values, f1 the modifiers (`ModData`).
pub const STATS: u64 = 0x0E;
/// Class progression: f2 the active class, f0 and f4 the per-class levels and ownership.
pub const CLASS: u64 = 0x14;
/// `FlatInventory`: a mob's ability slots.
pub const ABILITY_SLOTS: u64 = 0x16;
/// Player input: f0 the movement keys of `SetInput`, f2 and f3 its two axes; the official server
/// sent other players' input in it.
pub const INPUT: u64 = 0x24;
/// Ground and liquid state: f1 the kind of the block the entity is in or on.
pub const GROUND: u64 = 0x26;
/// Predicted spawn: f0 whether the server confirmed an entity the client may have made ahead of it.
pub const PREDICTED: u64 = 0x28;
/// Transform: f0 the position, f1 the velocity, f6 the rotation.
pub const TRANSFORM: u64 = 0x2E;
/// Respawn gate: f1 whether a respawn is allowed, f2 the world time it is allowed after.
pub const RESPAWN_GATE: u64 = 0x36;
/// Mob AI (brain): f8 the target, f15 the home block, f26 the yaw.
pub const AI: u64 = 0x56;
/// Locomotion and emote animation: section 0 f0 the locomotion state, which the client never
/// writes and trvd sends.
pub const LOCOMOTION: u64 = 0x58;
/// Hotbar mode and quick slots: f1 the mode.
pub const QUICK_SLOT: u64 = 0x5E;
/// Mob behaviour state machine: section 0 f0 the state's key (never written by the client, sent by
/// trvd), section 1 f0 the states.
pub const BEHAVIOUR: u64 = 0x76;
/// `minionMelee`'s behaviour state machine, the phoenix's: as [`BEHAVIOUR`].
pub const MINION_BEHAVIOUR: u64 = 0x25C;
/// A `wanderer` brain's behaviour state machine, a wandering NPC's: as [`BEHAVIOUR`].
pub const WANDER_BEHAVIOUR: u64 = 0x21A;
/// The behaviour state machine of a cave companion's follower: as [`BEHAVIOUR`] (its spawn's
/// 0xDE f1 is 79, seen with its states in the geode captures).
pub const FOLLOW_BEHAVIOUR: u64 = 0x9E;
/// Equipment (equipped-slot map): f0 the key bindings, f2 the hide flags.
pub const EQUIPMENT: u64 = 0x84;
/// Mount state: f1 the conveyance.
pub const CONVEYANCE: u64 = 0xA2;
/// Cash store (MTX): f2 the credits balance; the store's events travel on it.
pub const STORE: u64 = 0xA6;
/// Projectile: f1 the world time of its spawn (never written by the client, sent by trvd),
/// f2 its lifetime in seconds.
pub const PROJECTILE: u64 = 0xAE;

/// The returning projectile: 0xAE's fields in section 0, its turn in section 1.
pub const RETURNER: u64 = 0x22A;
/// Tags: f1 the added tags.
pub const TAGS: u64 = 0xD4;
/// Behaviour host: f1 the registry index of the component that runs the behaviour.
pub const BEHAVIOUR_HOST: u64 = 0xDE;
/// `BuildInventory` (the block bag).
pub const BLOCK_INVENTORY: u64 = 0x192;
/// Ability bar (inventory named Transient): f0 the slots.
pub const ABILITY_BAR: u64 = 0x194;
/// `ClassInventory` (equipped gear per class).
pub const CLASS_INVENTORY: u64 = 0x1C0;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FieldDef, Schema};

    #[test]
    fn wires_match_schema_components() {
        let schema = Schema::get();
        for (wire, reading) in [
            (
                ENTITY,
                "the player entity's own sections (entity kind 0; type 0 is not a registered \
                 component, and other kinds have their own)",
            ),
            (HEALTH, "health"),
            (RIGID_BODY, "rigid body (collision shape and physics)"),
            (STATS, "stats"),
            (CLASS, "class progression"),
            (ABILITY_SLOTS, "FlatInventory"),
            (GROUND, "ground and liquid state"),
            (TRANSFORM, "transform"),
            (RESPAWN_GATE, "respawn gate"),
            (AI, "mob AI (brain)"),
            (LOCOMOTION, "locomotion and emote animation"),
            (QUICK_SLOT, "hotbar mode and quick slots"),
            (BEHAVIOUR, "mob behaviour state machine"),
            (EQUIPMENT, "equipment (equipped-slot map)"),
            (CONVEYANCE, "mount state"),
            (STORE, "cash store (MTX)"),
            (TAGS, "tags"),
            (BEHAVIOUR_HOST, "behaviour host"),
            (BLOCK_INVENTORY, "BuildInventory (the block bag)"),
            (ABILITY_BAR, "ability bar (inventory named Transient)"),
            (CLASS_INVENTORY, "ClassInventory (equipped gear per class)"),
        ] {
            let component = schema.component(wire);
            assert_eq!(
                component.and_then(|c| c.reading.as_deref()),
                Some(reading),
                "{wire:#x}"
            );
            // Every one but the entity's own sections is registered.
            assert_eq!(
                component.is_some_and(|c| c.index.is_some() && c.registration.is_some()),
                wire != ENTITY,
                "{wire:#x}"
            );
        }
    }

    #[test]
    fn player_sections_follow_build() {
        // A player has two sections, the base entity's three fields and the player's nineteen.
        // The name and the social id travel to everyone. s1 f21, f22, f26 and f28 travel to the
        // owner only (absent from every stranger), and s0 f1 and s1 f27 never.
        let entity = Schema::get()
            .component(ENTITY)
            .expect("the entity's own sections");
        assert_eq!((entity.index, entity.registration.as_deref()), (None, None));
        let numbers = |section: usize, pick: fn(&FieldDef) -> bool| -> Vec<u64> {
            entity.sections[section]
                .iter()
                .filter(|f| pick(f))
                .map(|f| f.num)
                .collect()
        };
        assert_eq!(entity.sections.len(), 2);
        assert_eq!(numbers(0, |_| true), [0, 1, 2]);
        assert_eq!(
            numbers(1, |_| true),
            [
                0, 1, 2, 3, 4, 11, 12, 15, 18, 19, 20, 21, 22, 24, 25, 26, 27, 28, 29
            ]
        );
        assert_eq!(numbers(0, FieldDef::owner_only), [1]);
        assert_eq!(numbers(1, FieldDef::owner_only), [21, 22, 26, 27, 28]);
        assert_eq!(numbers(0, FieldDef::never_sent), [1]);
        assert_eq!(numbers(1, FieldDef::never_sent), [27]);
        for num in [2, 3] {
            assert!(
                entity.field(1, num).is_some_and(|f| f.flags == 0),
                "s1 f{num}"
            );
        }
    }
}

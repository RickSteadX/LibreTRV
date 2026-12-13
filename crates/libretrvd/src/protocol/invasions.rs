//! Invasions (`libretrv_world::invasions`): the `invasion` world service's 0x18A, kept in an
//! Elite or higher adventure world's entry while one is on, and its `WillSpawnInvader` warning.
//!
//! OBSERVED (aw, 2026-11-26): the service `invasion`'s 0x0 path `scenario/services/invasion_standard`
//! (the hub's `invasion_hub`), its 0x18A `{0: {0: [InvaderData {0: prefab, 1: tags}], 1: f64}}`,
//! `npc/turkey` and 300.0 (the hub's no invader and 600.0); the warning
//! `WORLD_NET_EVENT {0: the service's entity, 1: vec3f, 2: "WillSpawnInvader", 4: 197}`, to every
//! player of the world. The 457 schema lists no field of 0x18A: its body is written here by hand.

use libretrv_codec::RawMessage;

use super::events::net_event_message;
use crate::world::net_event::Param;

/// The invasion service's component (FACT, 0x18A, index 197).
pub const INVASION_COMPONENT: u64 = 0x18A;

/// The adventure worlds' service path's end, in place of the hub's `invasion_hub` (OBSERVED).
pub const STANDARD_INVASION: &str = "invasion_standard";

/// The Shores of the Everdark's service path's end (OBSERVED: its WORLD_DATA's services list
/// `invasion` of `invasion_shadow`).
pub const SHADOW_INVASION: &str = "invasion_shadow";

/// The hub's service path's end.
pub const HUB_INVASION: &str = "/invasion_hub";

/// The warning's name and constant (OBSERVED: 8 of 8; 197 the component's index).
const WILL_SPAWN_INVADER: &str = "WillSpawnInvader";
const INVASION_CONSTANT: u32 = 197;

/// The 0x18A of an invasion of `prefab`, every `every_s` seconds, no tags (ours: the one
/// observed tag is masked): the observed bytes with the prefab and the time put in.
#[must_use]
pub fn invasion_body(prefab: &str, every_s: f64) -> Vec<u8> {
    let mut body = vec![0x2E, 0x3E, 0xAE, 0x01, 0x00, 0x04];
    body.push(0x08);
    put_uleb(&mut body, prefab.len() as u64);
    body.extend_from_slice(prefab.as_bytes());
    // Field 1, the tags: an empty vector of strings.
    body.extend_from_slice(&[0xBE, 0x01, 0x08, 0x00, 0x08]);
    body.extend_from_slice(&[0x1E, 0x08, 0x16]);
    body.extend_from_slice(&every_s.to_le_bytes());
    body.extend_from_slice(&[0x1E, 0x1E]);
    body
}

fn put_uleb(out: &mut Vec<u8>, mut value: u64) {
    loop {
        let byte = (value & 0x7F) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

/// `WillSpawnInvader (vec3f point)` on the invasion service `service`.
#[must_use]
pub fn will_spawn_invader(service: u64, point: [f32; 3]) -> RawMessage {
    let params = [Param::Vec3f(point)];
    net_event_message(service, WILL_SPAWN_INVADER, &params, INVASION_CONSTANT)
}

/// `WORLD_SPAWN_ENTITY` of an `invasion_explosion` in form A with its transform alone (OBSERVED:
/// one form-A spawn with each invader, c1101b conn 8). INFERRED: its prefab's lifetime removes it,
/// so trvd never despawns it.
#[must_use]
pub fn explosion_spawn(entity: u64, asset: &str, at: [f32; 3]) -> RawMessage {
    super::entities::lone_spawn(entity, asset, at)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The body is the observed one, its invader and time put in: the hub's 600.0 form's tail,
    /// and the standard one's bytes with `npc/turkey` and 300.0 (their masked tag left out).
    #[test]
    fn the_invasion_body_has_the_observed_form() {
        let body = invasion_body("npc/turkey", 300.0);
        let mut want = vec![0x2E, 0x3E, 0xAE, 0x01, 0x00, 0x04, 0x08, 0x0A];
        want.extend_from_slice(b"npc/turkey");
        want.extend_from_slice(&[0xBE, 0x01, 0x08, 0x00, 0x08, 0x1E, 0x08, 0x16]);
        want.extend_from_slice(&[0, 0, 0, 0, 0, 0xC0, 0x72, 0x40, 0x1E, 0x1E]);
        assert_eq!(body, want);
        let sections = libretrv_content::binfab::parse_sections(&body);
        assert!(sections.is_complete(), "the body reads as binfab");
    }
}

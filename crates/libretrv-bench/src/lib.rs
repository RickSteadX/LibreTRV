//! Load benchmark for trvd. Each run starts a dedicated trvd, walks a rising number of
//! test-client players in random directions through a rising number of worlds, and records what
//! trvd, the players and the machine report.

pub mod column;
pub mod compare;
pub mod dungeons;
pub mod folder;
pub mod judge;
pub mod plan;
pub mod preflight;
pub mod probe;
pub mod report;
pub mod run;
pub mod sampler;
pub mod swarm;
pub mod units;
pub mod walker;

use std::net::Ipv4Addr;

/// Address of the bench trvd. It is a loopback address, which the live server never binds.
pub const ADDRESS: Ipv4Addr = Ipv4Addr::new(127, 0, 0, 2);
/// Number of world ports a run may use, counting from the first one.
pub const WORLD_PORTS: u16 = 100;

// The players run on a multi-thread runtime, so a session must be able to move between threads.
const _: () = {
    const fn sessions_are_send<T: Send>() {}
    sessions_are_send::<libretrv_client::Session>();
};

/// Ports of the bench trvd on [`ADDRESS`]. The defaults are 26560 for the AS and 26601 to 26700
/// for the worlds, which keeps them below the ephemeral range and away from the live server's
/// 6560 and 37001 and up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ports {
    pub as_port: u16,
    /// First world port. The hub takes it, and the run's worlds follow.
    pub port_base: u16,
}

impl Default for Ports {
    fn default() -> Self {
        Self {
            as_port: 26_560,
            port_base: 26_601,
        }
    }
}

impl Ports {
    /// Returns every port a run may use.
    pub fn all(self) -> impl Iterator<Item = u16> {
        let worlds = (0..WORLD_PORTS).filter_map(move |n| self.port_base.checked_add(n));
        std::iter::once(self.as_port).chain(worlds)
    }
}

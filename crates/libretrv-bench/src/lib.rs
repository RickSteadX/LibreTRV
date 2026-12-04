//! trvd's load benchmark: a rising number of test-client players walking in random directions
//! in a rising number of worlds of the bench's own trvd, with what trvd, the players and the
//! machine show.
//!
//! The frame: a run's folder and run.json ([`folder`]), the trvd.yaml and made-up hub entry of
//! a column ([`mod@column`]), the preflight of `trv-bench check` ([`preflight`]), and the
//! systemd user units a run makes, their caps read back and their stop by recorded name
//! ([`units`]). The players: their random walk ([`walker`]) and the sessions that walk it and
//! count what they see ([`swarm`]). What a step measured: the readers of /proc, cgroups and
//! trvd's log ([`probe`]), the thread that reads them and trvd's own numbers every second
//! ([`sampler`]), and the step's summary and the rules that judge it ([`judge`]). The sweep:
//! what a run does by its profile ([`plan`]) and the driver that does it ([`mod@run`]). What it
//! comes to: its report and summary table ([`report`]), and two runs compared ([`compare`]).
//!
//! Beside it, the dungeon sweep (`trv-dungeon-sweep`, [`dungeons`]): every overworld dungeon kit
//! spawned in a trvd of its own, its boss killed by an admin, and its portals checked as a
//! test-client player is sent them.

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

/// The bench trvd's address: loopback, which the live server never binds.
pub const ADDRESS: Ipv4Addr = Ipv4Addr::new(127, 0, 0, 2);
/// The world ports a run may take from the first one.
pub const WORLD_PORTS: u16 = 100;

// The players run on a multi-thread runtime, so a session must be able to move between threads.
const _: () = {
    const fn sessions_are_send<T: Send>() {}
    sessions_are_send::<libretrv_client::Session>();
};

/// The bench trvd's ports on [`ADDRESS`], by default 26560 for the AS and 26601 to 26700 for
/// the worlds: below the ephemeral range, apart from the live server's 6560 and 37001 up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ports {
    /// The AS port.
    pub as_port: u16,
    /// The first world port: the hub's, then the run's worlds.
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
    /// Every port a run may use.
    pub fn all(self) -> impl Iterator<Item = u16> {
        let worlds = (0..WORLD_PORTS).filter_map(move |n| self.port_base.checked_add(n));
        std::iter::once(self.as_port).chain(worlds)
    }
}

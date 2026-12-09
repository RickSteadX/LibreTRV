//! The per-world schedule of delayed delve steps, `Later {at, what}` (D0b; plan §1.1).
//!
//! A step a unit means to take a moment after an event ("+0.16-1.17 s later", its delay drawn
//! from the observed range in its data) waits here; the tick runs every due step, earliest first
//! and in push order at one time, before the heartbeat (`hooks::run_due`), and each
//! pushes its `Outgoing` as a hook does. A min-heap by time, kept as an ordered map so that the
//! world's state stays comparable.

use std::collections::BTreeMap;
use std::time::Instant;

/// A delayed step: each unit adds its own variants, and their arm in `hooks::step`.
#[derive(Debug, Clone, PartialEq)]
pub enum What {
    /// D3a's ([`super::path::PathStep`]).
    Path(super::path::PathStep),
    /// A modifier's step (D5b, [`super::mods::ModsStep`]).
    Mods(super::mods::ModsStep),
    /// A records step (D6c, [`super::records::RecordsStep`]).
    Records(super::records::RecordsStep),
    /// D3b's ([`super::lair::LairStep`]).
    Lair(super::lair::LairStep),
    /// D6a's ([`super::chests::LootStep`]).
    Loot(super::chests::LootStep),
    /// D4's ([`super::station::StationStep`]).
    Station(super::station::StationStep),
}

/// A world's delayed delve steps (module docs).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Later {
    steps: BTreeMap<(Instant, u64), What>,
    pushed: u64,
}

impl Later {
    /// `what` runs at the first tick at or after `at`.
    pub fn push(&mut self, at: Instant, what: What) {
        self.steps.insert((at, self.pushed), what);
        self.pushed += 1;
    }

    /// When the earliest step is due; `None` with none waiting.
    #[must_use]
    pub fn next_at(&self) -> Option<Instant> {
        self.steps.keys().next().map(|&(at, _)| at)
    }

    /// Whether no step waits.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// The steps due at `now`, taken out, earliest first and in push order at one time.
    pub fn take_due(&mut self, now: Instant) -> Vec<What> {
        let mut due = Vec::new();
        while let Some(entry) = self.steps.first_entry() {
            if entry.key().0 > now {
                break;
            }
            due.push(entry.remove());
        }
        due
    }
}

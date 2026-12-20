//! Schedules delayed delve steps per world, `Later {at, what}`.

use std::collections::BTreeMap;
use std::time::Instant;

/// A delayed step: each delve module adds its own variants, and their arm in `hooks::step`.
#[derive(Debug, Clone, PartialEq)]
pub enum What {
    /// A path step ([`super::path::PathStep`]).
    Path(super::path::PathStep),
    /// A modifier's step ([`super::mods::ModsStep`]).
    Mods(super::mods::ModsStep),
    /// A records step ([`super::records::RecordsStep`]).
    Records(super::records::RecordsStep),
    /// A lair step ([`super::lair::LairStep`]).
    Lair(super::lair::LairStep),
    /// A loot step ([`super::chests::LootStep`]).
    Loot(super::chests::LootStep),
    /// A station step ([`super::station::StationStep`]).
    Station(super::station::StationStep),
}

/// A world's delayed delve steps.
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

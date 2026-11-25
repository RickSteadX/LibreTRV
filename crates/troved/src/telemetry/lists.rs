//! The longest lists troved built for the client, counted by the encoders that hold their
//! length anyway, one compare each: a store tab's products, the own entity's claims, a
//! leaderboard's rows and a Marketplace search's records. The client draws a long list in one frame, and 670 Style tiles ran its
//! frame past its watchdog (docs/research/client-crashes.md section 9), so the element count is
//! the risk, not the frame's bytes.
//!
//! The encoders know no server, so the counts are the process's, like the callsite table
//! ([`super::layer`]): the book takes the longest since its last take and the lists past their
//! bound (`long_list` and `crash_risk`/`long_list/<list>`). Only tests run two servers in one
//! process.

use std::sync::atomic::{AtomicU64, Ordering};

/// A list the client draws whole.
#[derive(Debug, Clone, Copy)]
pub(crate) enum List {
    /// `HandleProductBookResponse`: a store tab's products.
    ProductBook,
    /// The own entity's 0x2E8 claims.
    Claims,
    /// `WORLD_LEADERBOARD_ENTRIES`: a leaderboard's rows.
    LeaderboardRows,
    /// `WORLD_MARKET_LISTINGS`: the records of one Marketplace search.
    MarketListings,
}

/// How many lists are counted.
pub(crate) const LISTS: usize = 4;

impl List {
    /// The list as the report names it: the message that carries it.
    fn key(self) -> &'static str {
        match self {
            Self::ProductBook => "HandleProductBookResponse",
            Self::Claims => "claims (0x2E8)",
            Self::LeaderboardRows => "WORLD_LEADERBOARD_ENTRIES",
            Self::MarketListings => "WORLD_MARKET_LISTINGS",
        }
    }
}

const ALL: [List; LISTS] = [
    List::ProductBook,
    List::Claims,
    List::LeaderboardRows,
    List::MarketListings,
];

static LONGEST: [AtomicU64; LISTS] = [const { AtomicU64::new(0) }; LISTS];
static OVER: [AtomicU64; LISTS] = [const { AtomicU64::new(0) }; LISTS];

/// A `list` of `len` elements was built; past `bound`, where it has one, it is counted.
pub(crate) fn listed(list: List, len: usize, bound: Option<usize>) {
    let at = list as usize;
    LONGEST[at].fetch_max(u64::try_from(len).unwrap_or(u64::MAX), Ordering::Relaxed);
    if bound.is_some_and(|bound| len > bound) {
        OVER[at].fetch_add(1, Ordering::Relaxed);
    }
}

/// Each list's name, its longest since the last take, and how many were past their bound in all.
pub(crate) fn take() -> [(&'static str, u64, u64); LISTS] {
    ALL.map(|list| {
        let at = list as usize;
        (
            list.key(),
            LONGEST[at].swap(0, Ordering::Relaxed),
            OVER[at].load(Ordering::Relaxed),
        )
    })
}

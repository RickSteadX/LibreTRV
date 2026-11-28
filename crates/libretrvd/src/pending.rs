//! Logins refused because their Glyph account is unknown, kept in memory for
//! `trvctl account pending` and `account allow-pending`.
//!
//! The list is bounded (`limits.pending_logins`); when it is full, the entry seen least
//! recently is dropped. Entries hold the full Glyph account id, since allowing one needs it, but
//! it never leaves trvd: results carry the masked form and a random token stands for the
//! entry. Nothing here is persisted.

use std::fmt;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use libretrv_admin::results::PendingLogin;
use libretrv_admin::types::mask_identifier;
use libretrv_admin::{PendingToken, Timestamp};

use crate::net::lock;
use crate::token::{RandomError, fill_random};

/// One refused login.
struct Entry {
    token: String,
    glyph_account_id: u64,
    first_seen: SystemTime,
    last_seen: SystemTime,
    attempts: u32,
}

/// The bounded list of refused logins.
pub(crate) struct PendingLogins {
    capacity: usize,
    entries: Mutex<Vec<Entry>>,
    /// Entries dropped because the list was full, for the telemetry (`misuse`/`pending_full`).
    dropped: AtomicU64,
}

impl fmt::Debug for PendingLogins {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PendingLogins")
            .field("capacity", &self.capacity)
            .field("entries", &lock(&self.entries).len())
            .finish()
    }
}

impl PendingLogins {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            entries: Mutex::new(Vec::new()),
            dropped: AtomicU64::new(0),
        }
    }

    /// Records a refused login of `glyph_account_id` and returns the entry's token.
    pub(crate) fn record(&self, glyph_account_id: u64) -> Result<String, RandomError> {
        let now = SystemTime::now();
        let mut entries = lock(&self.entries);
        if let Some(entry) = entries
            .iter_mut()
            .find(|entry| entry.glyph_account_id == glyph_account_id)
        {
            entry.last_seen = now;
            entry.attempts = entry.attempts.saturating_add(1);
            return Ok(entry.token.clone());
        }
        let token = new_token(&entries)?;
        if entries.len() >= self.capacity
            && let Some(oldest) = entries
                .iter()
                .enumerate()
                .min_by_key(|(_, entry)| entry.last_seen)
                .map(|(index, _)| index)
        {
            entries.swap_remove(oldest);
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
        entries.push(Entry {
            token: token.clone(),
            glyph_account_id,
            first_seen: now,
            last_seen: now,
            attempts: 1,
        });
        Ok(token)
    }

    /// How many entries were dropped because the list was full.
    pub(crate) fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// The entries, most recently seen first, as `account.pending` reports them.
    pub(crate) fn list(&self) -> Vec<PendingLogin> {
        let mut entries: Vec<PendingLogin> = lock(&self.entries)
            .iter()
            .map(|entry| PendingLogin {
                token: entry.token.clone(),
                masked_glyph_id: mask_identifier(&entry.glyph_account_id.to_string()),
                display_name: None,
                first_seen: timestamp(entry.first_seen),
                last_seen: timestamp(entry.last_seen),
                attempts: entry.attempts,
                account: None,
            })
            .collect();
        entries.sort_by_key(|entry| std::cmp::Reverse(entry.last_seen));
        entries
    }

    /// The Glyph account id behind `token`, if the entry still exists.
    pub(crate) fn lookup(&self, token: &PendingToken) -> Option<u64> {
        lock(&self.entries)
            .iter()
            .find(|entry| entry.token == token.as_str())
            .map(|entry| entry.glyph_account_id)
    }

    /// Forgets the entry of `glyph_account_id` (its account was allowed).
    pub(crate) fn remove(&self, glyph_account_id: u64) {
        lock(&self.entries).retain(|entry| entry.glyph_account_id != glyph_account_id);
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        lock(&self.entries).len()
    }
}

fn timestamp(time: SystemTime) -> Timestamp {
    Timestamp::from_system_time(time).unwrap_or_else(Timestamp::now)
}

/// `p-` and eight random hex digits, unique within the list.
fn new_token(entries: &[Entry]) -> Result<String, RandomError> {
    loop {
        let mut bytes = [0u8; 4];
        fill_random(&mut bytes)?;
        let token = format!("p-{:08x}", u32::from_le_bytes(bytes));
        if !entries.iter().any(|entry| entry.token == token) {
            return Ok(token);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_refusals_update_one_entry() {
        let pending = PendingLogins::new(4);
        let token = pending.record(918_273_645).unwrap();
        assert_eq!(pending.record(918_273_645).unwrap(), token);
        let list = pending.list();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].attempts, 2);
        assert_eq!(list[0].masked_glyph_id, "***645");
        assert!(list[0].first_seen <= list[0].last_seen);
        let parsed = PendingToken::new(token.clone()).unwrap();
        assert_eq!(pending.lookup(&parsed), Some(918_273_645));
        pending.remove(918_273_645);
        assert_eq!(pending.lookup(&parsed), None);
        assert!(token.starts_with("p-") && token.len() == 10);
    }

    #[test]
    fn the_least_recently_seen_entry_makes_room() {
        let pending = PendingLogins::new(2);
        pending.record(1).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        pending.record(2).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        pending.record(1).unwrap(); // 1 is now the most recent
        std::thread::sleep(std::time::Duration::from_millis(5));
        pending.record(3).unwrap();
        assert_eq!(pending.len(), 2);
        let ids: Vec<String> = pending
            .list()
            .into_iter()
            .map(|e| e.masked_glyph_id)
            .collect();
        assert_eq!(ids.len(), 2);
        let tokens: Vec<_> = pending.list().into_iter().map(|e| e.token).collect();
        let remaining: Vec<u64> = tokens
            .iter()
            .filter_map(|t| pending.lookup(&PendingToken::new(t.clone()).unwrap()))
            .collect();
        assert!(
            remaining.contains(&1) && remaining.contains(&3),
            "{remaining:?}"
        );
    }

    #[test]
    fn debug_shows_no_ids() {
        let pending = PendingLogins::new(2);
        pending.record(918_273_645).unwrap();
        assert!(!format!("{pending:?}").contains("918273645"));
    }
}

//! Moderation and server operations (docs/flows.md "Moderation"): bans and the maintenance lock
//! at login, chat mutes, the spam reports admins hear of, announcements, the message of the day,
//! the scheduled shutdown and the database's backups; the addresses of logins, kept
//! `admin.address_days` for alt links, and the live list of denied addresses (`access.deny`),
//! checked as each connection is taken. The admin methods that drive them are in
//! `crate::admin::moderation`; the store keeps the sanctions, reports, notes, addresses and
//! switches (`libretrv_store::Moderation`).

use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ipnet::IpNet;
use libretrv_codec::RawMessage;
use libretrv_store::{
    AccountId, AddressBanRow, MuteChannel, SanctionKind, Store, StoreError, backup,
};
use time::OffsetDateTime;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use crate::net::lock;
use crate::protocol;
use crate::server::Shared;
use crate::sessions::Session;

/// The official countdown before an update: the seconds left at each line and its key, which the
/// install's language file holds and the exe does not, so the server sent them (FACT; the
/// carrier, a keyed `#INFO` line, INFERRED).
pub(crate) const MARKS: [(u64, &str); 12] = [
    (4 * 3600, "$ScheduledShutdown_InFourHours"),
    (2 * 3600, "$ScheduledShutdown_InTwoHours"),
    (3600, "$ScheduledShutdown_InOneHour"),
    (1800, "$ScheduledShutdown_InThirtyMinutes"),
    (900, "$ScheduledShutdown_InFifteenMinutes"),
    (600, "$ScheduledShutdown_InTenMinutes"),
    (300, "$ScheduledShutdown_InFiveMinutes"),
    (180, "$ScheduledShutdown_InThreeMinutes"),
    (120, "$ScheduledShutdown_InTwoMinutes"),
    (60, "$ScheduledShutdown_InOneMinute"),
    (30, "$ScheduledShutdown_InThirtySeconds"),
    (15, "$ScheduledShutdown_InFifteenSeconds"),
];

/// The seconds left from which a countdown locks logins: its one-minute line says "starting
/// player disconnections" (FACT, the line; ours, the lock).
pub(crate) const LOCK_AT: u64 = 60;

/// The exit status of a stop an admin asked to be a restart (`server.shutdown` with `restart`):
/// EX_TEMPFAIL, not 0, so that systemd's `Restart=on-failure` starts trvd again.
pub const EXIT_RESTART: u8 = 75;

/// A chat mute in force on a session ([`Session::muted`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Mute {
    /// The one kind of chat it covers; every kind when `None`.
    pub(crate) channel: Option<MuteChannel>,
    /// When it ends; for good when `None`.
    pub(crate) ends: Option<OffsetDateTime>,
}

/// Where and how often trvd copies its database (`store.backup_dir`, `store.backup_keep`,
/// `store.backup_every_h`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupPlan {
    /// The copies' folder; `backups` beside the database when `None`.
    pub dir: Option<PathBuf>,
    /// The newest copies kept.
    pub keep: usize,
    /// The time between automatic copies; none when `None` (an admin's `server.backup` only).
    pub every: Option<Duration>,
}

impl Default for BackupPlan {
    fn default() -> Self {
        Self {
            dir: None,
            keep: 7,
            every: None,
        }
    }
}

/// A countdown to a stop.
struct Countdown {
    at: OffsetDateTime,
    restart: bool,
    cancel: CancellationToken,
}

/// What trvd keeps of moderation in memory: the switches (read from the store at the start),
/// the countdown, and the stop it ends in.
pub(crate) struct Moderation {
    /// `server.lock`'s switch, kept in the store too.
    locked: AtomicBool,
    /// A countdown's lock, from its last minute on; in memory only.
    closing: AtomicBool,
    motd: Mutex<Option<String>>,
    countdown: Mutex<Option<Countdown>>,
    /// Cancelled when a countdown comes due: `RunningServer::run_until` stops then.
    pub(crate) stop: CancellationToken,
    /// Whether that stop is a restart.
    restart: Arc<AtomicBool>,
    pub(crate) backups: BackupPlan,
    /// The database's file; `None` for a store in memory, which has no backups.
    db_path: Option<PathBuf>,
    backing_up: AtomicBool,
    /// The address bans in force (`access.deny`), each network with its end; the store keeps
    /// them, and this copy is set again after each change.
    denied: Mutex<Vec<(IpNet, Option<OffsetDateTime>)>>,
    /// Days a login's address is kept (`admin.address_days`); 0 keeps none.
    pub(crate) address_days: u32,
}

impl Moderation {
    pub(crate) fn new(
        backups: BackupPlan,
        db_path: Option<PathBuf>,
        locked: bool,
        motd: Option<String>,
        address_days: u32,
    ) -> Self {
        Self {
            denied: Mutex::new(Vec::new()),
            address_days,
            locked: AtomicBool::new(locked),
            closing: AtomicBool::new(false),
            motd: Mutex::new(motd),
            countdown: Mutex::new(None),
            stop: CancellationToken::new(),
            restart: Arc::new(AtomicBool::new(false)),
            backups,
            db_path,
            backing_up: AtomicBool::new(false),
        }
    }

    /// Takes `rows`, the address bans in force, as the live deny list.
    pub(crate) fn set_denied(&self, rows: &[AddressBanRow]) {
        let nets = rows.iter().filter_map(|row| {
            let net = row.network.parse::<IpNet>().ok().or_else(|| {
                let ip = row.network.parse::<IpAddr>().ok()?;
                Some(IpNet::from(crate::net::canonical_ip(ip)))
            });
            if net.is_none() {
                warn!(
                    ban = row.id,
                    "an address ban's network does not parse; it is skipped"
                );
            }
            Some((net?, row.ends_at))
        });
        *lock(&self.denied) = nets.collect();
    }

    /// Whether `ip` is in a network denied now.
    pub(crate) fn denies(&self, ip: IpAddr) -> bool {
        let ip = crate::net::canonical_ip(ip);
        let now = OffsetDateTime::now_utc();
        lock(&self.denied)
            .iter()
            .any(|(net, ends)| ends.is_none_or(|end| end > now) && net.contains(&ip))
    }

    /// Whether logins are kept to staff and chat admins: by `server.lock`, or by a countdown's
    /// last minute.
    pub(crate) fn locked(&self) -> bool {
        self.locked.load(Ordering::Relaxed) || self.closing.load(Ordering::Relaxed)
    }

    pub(crate) fn set_locked(&self, on: bool) {
        self.locked.store(on, Ordering::Relaxed);
    }

    pub(crate) fn motd(&self) -> Option<String> {
        lock(&self.motd).clone()
    }

    pub(crate) fn set_motd(&self, motd: Option<String>) {
        *lock(&self.motd) = motd;
    }

    /// The countdown's end and whether it is a restart, when one runs.
    pub(crate) fn countdown(&self) -> Option<(OffsetDateTime, bool)> {
        lock(&self.countdown)
            .as_ref()
            .map(|countdown| (countdown.at, countdown.restart))
    }

    /// The flag `main` reads once trvd stopped: whether the stop was a restart.
    pub(crate) fn restart_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.restart)
    }

    /// The backups' folder: `store.backup_dir`, else `backups` beside the database.
    pub(crate) fn backup_dir(&self) -> Option<PathBuf> {
        self.backups.dir.clone().or_else(|| {
            let db = self.db_path.as_ref()?;
            Some(db.parent()?.join("backups"))
        })
    }
}

/// Whether `account` is banned now (`account.ban`); a login of it gets `$LoginBanned`.
///
/// # Errors
///
/// The store's.
pub(crate) fn banned(store: &mut Store, account: AccountId) -> Result<bool, StoreError> {
    let now = OffsetDateTime::now_utc();
    let bans = store
        .moderation()
        .in_force(account, SanctionKind::Ban, now)?;
    Ok(!bans.is_empty())
}

/// Whether a login of `account` passes the maintenance lock: a chat admin's or moderator's
/// (`admin.chat_accounts`, `admin.moderators`) or staff's, privilege 400 or more
/// (`account.privilege`).
pub(crate) fn passes_lock(shared: &Shared, store: &mut Store, account: AccountId) -> bool {
    if shared.chat_accounts.contains(account) || shared.chat_moderators.contains(&account) {
        return true;
    }
    let Ok(profile) = store.profile().load(account) else {
        return false;
    };
    let extra = profile.meta.and_then(|row| row.value.extra);
    let privilege = extra
        .as_ref()
        .and_then(|extra| extra.get(crate::world::host::PRIVILEGE_KEY))
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(0);
    privilege >= crate::world::host::STAFF_PRIVILEGE
}

/// The mutes of `account` in force, as a session keeps them.
fn mutes_of(store: &mut Store, account: AccountId) -> Result<Vec<Mute>, StoreError> {
    let now = OffsetDateTime::now_utc();
    let rows = store
        .moderation()
        .in_force(account, SanctionKind::Mute, now)?;
    Ok(rows
        .into_iter()
        .map(|row| Mute {
            channel: row.channel,
            ends: row.ends_at,
        })
        .collect())
}

/// Reads the mutes of `session`'s account into it (at its login, and after an admin's
/// `account.mute` or `account.unmute`); a store that fails leaves it unmuted, logged.
pub(crate) async fn load_mutes(shared: &Shared, session: &Session) {
    let account = session.account.id;
    let mutes = shared
        .store
        .call(move |store| mutes_of(store, account))
        .await;
    match mutes {
        Ok(Ok(mutes)) => session.set_mutes(mutes),
        Ok(Err(error)) => warn!(%error, "the account's chat mutes do not read"),
        Err(error) => warn!(%error, "the account's chat mutes do not read"),
    }
}

/// Whether `session` is muted in its world's world and say channels: the `CHANNEL_JOIN` f2 of
/// their joins (FACT `FUN_1404c0850`: the client prints `$Chat_JoinedMuteChannelFormat`, "Can
/// listen to channel {0}").
pub(crate) fn muted_world_channels(session: &Session) -> [bool; 2] {
    [
        session.muted(MuteChannel::World).is_some(),
        session.muted(MuteChannel::Say).is_some(),
    ]
}

/// The line that tells a muted player online of its mute (ours: the official server's is
/// UNKNOWN; `CHAT_ERROR` 9 answers each line it says after).
pub(crate) fn muted_line(channel: Option<MuteChannel>, ends: Option<OffsetDateTime>) -> String {
    let scope = channel.map_or_else(
        || "chat".to_owned(),
        |only| format!("{} chat", only.as_str()),
    );
    match ends {
        Some(end) => format!(
            "An admin muted you in {scope} until {} UTC.",
            crate::moderation::utc_minute(end)
        ),
        None => format!("An admin muted you in {scope}."),
    }
}

/// `at` as `2026-12-06 21:30`.
pub(crate) fn utc_minute(at: OffsetDateTime) -> String {
    let at = at.to_offset(time::UtcOffset::UTC);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        at.year(),
        u8::from(at.month()),
        at.day(),
        at.hour(),
        at.minute()
    )
}

/// The lines after the login's notices: the message of the day as a system line, when one is
/// set (OBSERVED: one or two `#INFO` lines in every official login, their text redacted).
pub(crate) fn login_lines(shared: &Shared, connection: u64) -> Vec<RawMessage> {
    shared
        .moderation
        .motd()
        .map(|motd| protocol::system_line(connection, &motd))
        .into_iter()
        .collect()
}

/// Puts `line(session)` in the chat of every live session, or those assigned to `world`;
/// returns how many.
pub(crate) fn announce(
    shared: &Shared,
    world: Option<libretrv_store::WorldId>,
    line: impl Fn(&Session) -> RawMessage,
) -> u32 {
    let mut told = 0;
    for session in shared.registry.live_sessions() {
        if world.is_some_and(|world| session.assignment().world != world) {
            continue;
        }
        if session.post_line(line(&session)) {
            told += 1;
        }
    }
    told
}

/// Tells the chat admins and moderators online (`admin.chat_accounts`, `admin.moderators`) `text`:
/// a spam report came in, a move past a player's speed (ours).
pub(crate) fn tell_admins(shared: &Shared, text: &str) {
    for session in shared.registry.live_sessions() {
        let account = session.account.id;
        if shared.chat_accounts.contains(account) || shared.chat_moderators.contains(&account) {
            session.post_line(protocol::system_line(session.id, text));
        }
    }
}

/// Starts the countdown to a stop in `seconds` (a restart with `restart`), calling off one that
/// runs: the official lines at the marks still ahead, a line of ours first when `seconds` is no
/// mark, logins locked from [`LOCK_AT`] seconds on, then the stop.
pub(crate) fn schedule_shutdown(shared: &Arc<Shared>, seconds: u64, restart: bool) {
    let at = OffsetDateTime::now_utc() + Duration::from_secs(seconds);
    let cancel = CancellationToken::new();
    let before = lock(&shared.moderation.countdown).replace(Countdown {
        at,
        restart,
        cancel: cancel.clone(),
    });
    if let Some(before) = before {
        before.cancel.cancel();
    }
    info!(seconds, restart, "a shutdown is counting down");
    if !MARKS.iter().any(|(mark, _)| *mark == seconds) && seconds > 0 {
        let text = format!(
            "The servers are coming down for an update in {}.",
            spell_seconds(seconds)
        );
        announce(shared, None, |session| {
            protocol::system_line(session.id, &text)
        });
    }
    let end = tokio::time::Instant::now() + Duration::from_secs(seconds);
    if seconds <= LOCK_AT {
        shared.moderation.closing.store(true, Ordering::Relaxed);
    }
    let tracker = shared.tracker.clone();
    let shared = Arc::clone(shared);
    tracker.spawn(async move {
        for (mark, key) in MARKS.into_iter().filter(|(mark, _)| *mark <= seconds) {
            let due = end - Duration::from_secs(mark);
            tokio::select! {
                () = cancel.cancelled() => return,
                () = shared.shutdown.cancelled() => return,
                () = tokio::time::sleep_until(due) => {}
            }
            if mark <= LOCK_AT {
                shared.moderation.closing.store(true, Ordering::Relaxed);
            }
            announce(&shared, None, |session| {
                protocol::keyed_system_line(session.id, key, &[])
            });
        }
        tokio::select! {
            () = cancel.cancelled() => return,
            () = shared.shutdown.cancelled() => return,
            () = tokio::time::sleep_until(end) => {}
        }
        shared.moderation.closing.store(true, Ordering::Relaxed);
        shared.moderation.restart.store(restart, Ordering::Relaxed);
        info!(restart, "the countdown is over; trvd stops");
        shared.moderation.stop.cancel();
    });
}

/// Calls the countdown off: its lock is lifted and the players are told (ours); `false` when
/// none ran.
pub(crate) fn cancel_shutdown(shared: &Shared) -> bool {
    let Some(countdown) = lock(&shared.moderation.countdown).take() else {
        return false;
    };
    countdown.cancel.cancel();
    shared.moderation.closing.store(false, Ordering::Relaxed);
    info!("the countdown was called off");
    announce(shared, None, |session| {
        protocol::system_line(
            session.id,
            "The update was called off; the servers stay up.",
        )
    });
    true
}

/// `seconds` in words: `7 minutes 30 seconds`.
fn spell_seconds(seconds: u64) -> String {
    let unit = |n: u64, one: &str| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {one}s")
        }
    };
    let (hours, minutes, rest) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    let parts: Vec<String> = [(hours, "hour"), (minutes, "minute"), (rest, "second")]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, one)| unit(n, one))
        .collect();
    parts.join(" ")
}

/// Why a backup was not written.
#[derive(Debug, thiserror::Error)]
pub(crate) enum BackupError {
    #[error("the store is in memory; there is no file to copy")]
    InMemory,
    #[error("a backup is being written")]
    Busy,
    #[error("{0}")]
    Store(#[from] StoreError),
    #[error("the backup's thread failed: {0}")]
    Thread(String),
}

/// Writes a backup of the database (`libretrv_store::backup`) on a blocking thread of its own,
/// while the store goes on; one at a time.
pub(crate) async fn backup(shared: &Shared) -> Result<backup::Written, BackupError> {
    let moderation = &shared.moderation;
    let (Some(db), Some(dir)) = (moderation.db_path.clone(), moderation.backup_dir()) else {
        return Err(BackupError::InMemory);
    };
    if moderation.backing_up.swap(true, Ordering::AcqRel) {
        return Err(BackupError::Busy);
    }
    let keep = moderation.backups.keep;
    let written = tokio::task::spawn_blocking(move || {
        backup::write(&db, &dir, keep, OffsetDateTime::now_utc())
    })
    .await;
    moderation.backing_up.store(false, Ordering::Release);
    match written {
        Ok(Ok(written)) => {
            info!(
                path = %written.path.display(),
                bytes = written.bytes,
                kept = written.kept.len(),
                removed = written.removed.len(),
                "database backup written"
            );
            Ok(written)
        }
        Ok(Err(error)) => Err(BackupError::Store(error)),
        Err(error) => Err(BackupError::Thread(error.to_string())),
    }
}

/// Writes a backup every `store.backup_every_h` hours, audited as trvd's own `server.backup`.
pub(crate) fn serve_backups(shared: &Arc<Shared>) {
    let Some(every) = shared.moderation.backups.every else {
        return;
    };
    let shared = Arc::clone(shared);
    let tracker = shared.tracker.clone();
    tracker.spawn(async move {
        let mut ticks = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
        loop {
            tokio::select! {
                () = shared.shutdown.cancelled() => return,
                _ = ticks.tick() => {}
            }
            let note = match backup(&shared).await {
                Ok(written) => format!(
                    "{} ({} bytes, {} kept, {} removed)",
                    written.path.display(),
                    written.bytes,
                    written.kept.len(),
                    written.removed.len()
                ),
                Err(error) => {
                    warn!(%error, "the scheduled database backup failed");
                    format!("failed: {error}")
                }
            };
            let audited = shared
                .store
                .call(move |store| {
                    crate::admin::audit(
                        store,
                        libretrv_store::Actor::server(),
                        "server.backup",
                        "server",
                        &note,
                    )
                })
                .await;
            if !matches!(audited, Ok(Ok(()))) {
                warn!("the scheduled backup's audit row was not written");
            }
        }
    });
}

/// Reads the address bans in force from the store into the live deny list, then ends the
/// sessions whose address it denies; returns how many ended.
pub(crate) async fn load_denied(shared: &Shared) -> Result<usize, String> {
    let now = OffsetDateTime::now_utc();
    let rows = shared
        .store
        .call(move |store| store.moderation().address_bans(false, now))
        .await
        .map_err(|gone| gone.to_string())?
        .map_err(|error| error.to_string())?;
    shared.moderation.set_denied(&rows);
    let mut ended = 0;
    for session in shared.registry.live_sessions() {
        if session
            .address()
            .is_some_and(|ip| shared.moderation.denies(ip))
        {
            shared.registry.end(&session, "an admin denied its address");
            ended += 1;
        }
    }
    Ok(ended)
}

/// Keeps that `account` logged in from `ip` now, for alt links, unless `admin.address_days` is 0.
pub(crate) async fn logged_in_from(shared: &Shared, account: AccountId, ip: IpAddr) {
    if shared.moderation.address_days == 0 {
        return;
    }
    let address = crate::net::canonical_ip(ip).to_string();
    let now = OffsetDateTime::now_utc();
    let kept = shared
        .store
        .call(move |store| store.moderation().logged_in_from(account, &address, now))
        .await;
    if !matches!(kept, Ok(Ok(()))) {
        warn!(%account, "a login's address was not kept");
    }
}

/// Deletes the login addresses older than `admin.address_days` (all of them when it is 0), now
/// and then every hour while trvd runs.
pub(crate) fn serve_address_pruning(shared: &Arc<Shared>) {
    const EVERY: Duration = Duration::from_secs(3600);
    let task = Arc::clone(shared);
    shared.tracker.spawn(async move {
        loop {
            let days = i64::from(task.moderation.address_days);
            let before = OffsetDateTime::now_utc() - time::Duration::days(days);
            let pruned = task
                .store
                .call(move |store| store.moderation().forget_addresses(before))
                .await;
            match pruned {
                Ok(Ok(0)) => {}
                Ok(Ok(rows)) => info!(rows, "old login addresses forgotten"),
                _ => warn!("old login addresses were not forgotten"),
            }
            tokio::select! {
                () = task.shutdown.cancelled() => return,
                () = tokio::time::sleep(EVERY) => {}
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn countdown_words_and_marks() {
        assert_eq!(spell_seconds(450), "7 minutes 30 seconds");
        assert_eq!(spell_seconds(3661), "1 hour 1 minute 1 second");
        assert!(MARKS.windows(2).all(|pair| pair[0].0 > pair[1].0));
        assert_eq!(
            muted_line(Some(MuteChannel::Global), None),
            "An admin muted you in global chat."
        );
    }

    /// A chosen name is held to the official length, then to the word list; each refusal
    /// answers with the install's key.
    #[test]
    fn names_are_refused_with_the_official_keys() {
        use libretrv_store::NameRefusal;
        let refusal = |name: &str| {
            NameRefusal::of_form(name)
                .or_else(|| crate::auth::inappropriate(name))
                .map(crate::auth::name_refusal_text)
        };
        assert_eq!(refusal("Ab"), Some("$Name_TooShort"));
        assert_eq!(refusal(&"a".repeat(20)), Some("$Name_TooLong"));
        assert_eq!(refusal("Bad name"), Some("$Name_InvalidCharacter"));
        assert_eq!(refusal("GM_Helper"), Some("$PlayerName_ErrorInappropriate"));
        assert_eq!(refusal(&"a".repeat(19)), None);
        assert_eq!(refusal("Gunslinger"), None);
    }
}

//! Byte and link accounting: what each connection moved on the wire, per player and in all, and
//! the day's totals kept across restarts, for `trvctl net` and the optional `network.budget`.
//! It measures and warns; it never holds anything back.
//!
//! - Every [`crate::net::Conn`] counts the bytes its socket took and gave ([`Link`]): after
//!   deflate, encryption and framing, the TCP payload. The packets' headers (IP, TCP, a tunnel's)
//!   are not in it, and a metered link counts them too.
//! - Once a second [`serve`] folds them into the totals: in all since the start, per player (the
//!   connections of its session, across world changes) and per UTC day. The days are written
//!   beside the database every minute and at shutdown, and read back at the start.
//! - Every few seconds each connection's TCP state is read from the kernel ([`diag`]): smoothed
//!   round trip, its variation and the share sent again.
//! - With `network.budget`, the first time a period's bytes (both ways) pass 50, 75 and 90 % of
//!   it, a warning goes to the log, to the telemetry (`pressure`/`budget_50`, ...) and as a system
//!   line to the accounts of `admin.chat_accounts` in game.

pub(crate) mod diag;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use libretrv_store::AccountId;
use serde::{Deserialize, Serialize};
use time::{Date, Month, OffsetDateTime};
use tracing::{debug, info, warn};

use crate::net::lock;
use crate::server::Shared;
use diag::{Diag, TcpSample};

/// What a budget counts its bytes over (`network.budget.period`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BudgetPeriod {
    /// The UTC day.
    Day,
    /// The UTC month.
    Month,
}

/// `network.budget`: the bytes trvd may move in a period, both ways, which the accounting warns
/// about at 50, 75 and 90 %.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budget {
    /// The bytes.
    pub bytes: u64,
    /// The period.
    pub period: BudgetPeriod,
}

/// A share of the budget passed ([`Traffic::fold`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BudgetWarning {
    /// The highest of [`BUDGET_WARNINGS`] passed.
    pub(crate) share: u8,
    /// What the admins are told.
    pub(crate) text: String,
}

/// The shares of a budget that warn, in percent.
pub(crate) const BUDGET_WARNINGS: [u8; 3] = [50, 75, 90];

/// How long a connection's rate is measured over; ours.
const RATE_WINDOW: usize = 10;

/// Every how many folds the connections' TCP state is read; ours.
const TCP_EVERY: u64 = 5;

/// Every how many folds the days are written; ours.
const WRITE_EVERY: u64 = 60;

/// Days of totals kept in the file: two months, enough for a month's budget.
const DAYS_KEPT: i64 = 62;

/// What a connection carries ([`Link::set_role`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Role {
    As = 0,
    World = 1,
    Map = 2,
}

/// Bytes both ways.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Moved {
    /// From the peers.
    pub(crate) read: u64,
    /// To the peers.
    pub(crate) written: u64,
}

impl Moved {
    fn add(&mut self, other: Self) {
        self.read = self.read.saturating_add(other.read);
        self.written = self.written.saturating_add(other.written);
    }

    fn since(self, earlier: Self) -> Self {
        Self {
            read: self.read.saturating_sub(earlier.read),
            written: self.written.saturating_sub(earlier.written),
        }
    }

    /// Both ways together, what a metered link counts.
    pub(crate) fn both(self) -> u64 {
        self.read.saturating_add(self.written)
    }
}

/// One connection's socket as the accounting sees it; [`crate::net::Conn`] counts into it.
#[derive(Debug)]
pub(crate) struct Link {
    id: u64,
    addresses: Option<(SocketAddr, SocketAddr)>,
    role: AtomicU8,
    /// The account whose session it serves, once its login named it (0: none yet).
    account: AtomicU64,
    /// Bytes read from the socket.
    pub(crate) read: AtomicU64,
    /// Bytes written to it.
    pub(crate) written: AtomicU64,
}

impl Link {
    /// A link not counted anywhere, for a connection without accounting.
    pub(crate) fn detached(addresses: Option<(SocketAddr, SocketAddr)>, role: Role) -> Self {
        Self {
            id: 0,
            addresses,
            role: AtomicU8::new(role as u8),
            account: AtomicU64::new(0),
            read: AtomicU64::new(0),
            written: AtomicU64::new(0),
        }
    }

    /// The connection turned out to carry `role` (a world port's map data).
    pub(crate) fn set_role(&self, role: Role) {
        self.role.store(role as u8, Ordering::Relaxed);
    }

    fn role(&self) -> Role {
        match self.role.load(Ordering::Relaxed) {
            0 => Role::As,
            1 => Role::World,
            _ => Role::Map,
        }
    }

    /// Its login named `account`: its bytes count for that player.
    pub(crate) fn set_account(&self, account: AccountId) {
        self.account
            .store(u64::try_from(account.0).unwrap_or(0), Ordering::Relaxed);
    }

    fn account(&self) -> Option<AccountId> {
        let id = self.account.load(Ordering::Relaxed);
        (id != 0).then(|| AccountId(i64::try_from(id).unwrap_or(i64::MAX)))
    }

    fn moved(&self) -> Moved {
        Moved {
            read: self.read.load(Ordering::Relaxed),
            written: self.written.load(Ordering::Relaxed),
        }
    }
}

/// What the book keeps of a live link.
#[derive(Debug, Default)]
struct Seen {
    /// Its bytes already in the totals.
    folded: Moved,
    /// Its bytes at the last folds, the newest last, for its rate.
    history: VecDeque<(Instant, Moved)>,
    tcp: Option<TcpSample>,
}

/// The totals ([`Traffic`]).
#[derive(Debug, Default)]
struct Book {
    total: Moved,
    history: VecDeque<(Instant, Moved)>,
    seen: HashMap<u64, Seen>,
    /// The bytes of the closed connections of each player's session.
    sessions: HashMap<AccountId, Moved>,
    days: BTreeMap<Date, Moved>,
    /// The budget period last warned of, and the share.
    warned: Option<(String, u8)>,
    /// The bytes this run counted in the budget's period, and since when.
    in_period: Option<(String, Moved, Instant)>,
}

/// The server's accounting (module docs).
pub(crate) struct Traffic {
    links: Mutex<HashMap<u64, Arc<Link>>>,
    next: AtomicU64,
    book: Mutex<Book>,
    budget: Option<Budget>,
    file: Option<PathBuf>,
    started: Instant,
}

/// What the file beside the database holds.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Saved {
    days: BTreeMap<String, Moved>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    warned: Option<(String, u8)>,
}

impl Traffic {
    /// The accounting, with `budget`, its days kept in `file` (read now when it exists).
    pub(crate) fn new(budget: Option<Budget>, file: Option<PathBuf>) -> Self {
        let mut book = Book::default();
        if let Some(file) = &file {
            match read_saved(file) {
                Ok(Some(saved)) => {
                    book.days = (saved.days.into_iter())
                        .filter_map(|(day, moved)| Some((parse_day(&day)?, moved)))
                        .collect();
                    book.warned = saved.warned;
                }
                Ok(None) => {}
                Err(error) => {
                    warn!(file = %file.display(), %error, "the day totals do not read; counting anew");
                }
            }
        }
        Self {
            links: Mutex::new(HashMap::new()),
            next: AtomicU64::new(1),
            book: Mutex::new(book),
            budget,
            file,
            started: Instant::now(),
        }
    }

    /// Counts a new connection between `addresses` (local, peer).
    pub(crate) fn open(
        &self,
        addresses: Option<(SocketAddr, SocketAddr)>,
        role: Role,
    ) -> Arc<Link> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let link = Arc::new(Link {
            id,
            ..Link::detached(addresses, role)
        });
        lock(&self.links).insert(id, Arc::clone(&link));
        link
    }

    /// The connection of `link` closed: its last bytes go to the totals, and all of them to its
    /// player's session.
    pub(crate) fn close(&self, link: &Link) {
        if lock(&self.links).remove(&link.id).is_none() {
            return;
        }
        let moved = link.moved();
        let mut book = lock(&self.book);
        let seen = book.seen.remove(&link.id).unwrap_or_default();
        book.fold(moved.since(seen.folded), today());
        if let Some(account) = link.account() {
            book.sessions.entry(account).or_default().add(moved);
        }
    }

    fn live(&self) -> Vec<Arc<Link>> {
        lock(&self.links).values().cloned().collect()
    }

    /// Folds what the live connections moved since the last call into the totals (module docs),
    /// reading their TCP state with `diag` when given; the warning a budget share passed asks
    /// for, if any.
    pub(crate) fn fold(&self, diag: Option<&mut Diag>, now: Instant) -> Option<BudgetWarning> {
        let links = self.live();
        let samples: Vec<Option<TcpSample>> = match diag {
            Some(diag) => links.iter().map(|link| sample(diag, link)).collect(),
            None => vec![None; links.len()],
        };
        self.fold_links(links.into_iter().zip(samples).collect(), now)
    }

    /// [`Traffic::fold`] of `links`, live when the caller listed them, each with its TCP state
    /// when read. A link that closed since is [`Traffic::close`]'s to fold: under the book's lock
    /// it is skipped, else its bytes would count twice and its entry stay behind. (The book's
    /// lock is taken before the links', which `close` never holds together.)
    fn fold_links(
        &self,
        links: Vec<(Arc<Link>, Option<TcpSample>)>,
        now: Instant,
    ) -> Option<BudgetWarning> {
        let today = today();
        let mut book = lock(&self.book);
        let open = lock(&self.links);
        let links: Vec<_> = (links.into_iter())
            .filter(|(link, _)| open.contains_key(&link.id))
            .collect();
        drop(open);
        for (link, sample) in &links {
            let moved = link.moved();
            let seen = book.seen.entry(link.id).or_default();
            let delta = moved.since(seen.folded);
            seen.folded = moved;
            push(&mut seen.history, now, moved);
            if let Some(sample) = sample {
                seen.tcp = Some(*sample);
            }
            book.fold(delta, today);
        }
        let total = book.total;
        push(&mut book.history, now, total);
        // A player's session ends with its last connection.
        let accounts: Vec<AccountId> = (links.iter())
            .filter_map(|(link, _)| link.account())
            .collect();
        book.sessions
            .retain(|account, _| accounts.contains(account));
        let budget = self.budget?;
        book.warning(budget, today, now)
    }

    /// The totals for `trvctl net`, the players' names left for the caller.
    pub(crate) fn report(&self) -> NetView {
        let now_day = today();
        // The links listed under the book's lock: one closed before is in its session's bytes
        // alone (`fold_links`).
        let book = lock(&self.book);
        let links = self.live();
        let mut players: BTreeMap<AccountId, PlayerView> = BTreeMap::new();
        let mut anonymous = 0;
        for link in &links {
            let Some(account) = link.account() else {
                anonymous += 1;
                continue;
            };
            let player = players.entry(account).or_insert_with(|| PlayerView {
                account,
                connections: 0,
                moved: book.sessions.get(&account).copied().unwrap_or_default(),
                rate: Moved::default(),
                tcp_rtt: None,
                sent: 0,
                retransmitted: 0,
            });
            player.connections += 1;
            player.moved.add(link.moved());
            let Some(seen) = book.seen.get(&link.id) else {
                continue;
            };
            player.rate.add(rate(&seen.history));
            if let Some(tcp) = seen.tcp {
                // The world connection's round trip is the one play feels.
                if link.role() == Role::World || player.tcp_rtt.is_none() {
                    player.tcp_rtt = Some((tcp.rtt_us, tcp.rttvar_us));
                }
                player.sent += tcp.sent;
                player.retransmitted += tcp.retransmitted;
            }
        }
        let period = self.budget.map(|budget| {
            let used = book.used(budget.period, now_day);
            let ends = period_end(budget.period, now_day);
            let left = ends - OffsetDateTime::now_utc();
            let average = book
                .in_period
                .as_ref()
                .filter(|(key, ..)| *key == period_key(budget.period, now_day))
                .map(|(_, moved, since)| {
                    let secs = since.elapsed().as_secs_f64().max(1.0);
                    moved.both() as f64 / secs
                })
                .unwrap_or_default();
            let projected = used.both() as f64 + average * left.as_seconds_f64().max(0.0);
            BudgetView {
                budget,
                used,
                projected: projected as u64,
                ends,
            }
        });
        NetView {
            players: players.into_values().collect(),
            anonymous,
            total: book.total,
            rate: rate(&book.history),
            today: book.days.get(&now_day).copied().unwrap_or_default(),
            day: now_day,
            budget: period,
            uptime: self.started.elapsed(),
        }
    }

    /// Writes the days to the file, if it has one.
    pub(crate) fn save(&self) {
        let Some(file) = &self.file else {
            return;
        };
        let saved = {
            let book = lock(&self.book);
            Saved {
                days: (book.days.iter())
                    .map(|(day, moved)| (day.to_string(), *moved))
                    .collect(),
                warned: book.warned.clone(),
            }
        };
        if let Err(error) = write_saved(file, &saved) {
            warn!(file = %file.display(), %error, "the day totals could not be written");
        }
    }
}

impl Book {
    fn fold(&mut self, delta: Moved, today: Date) {
        if delta == Moved::default() {
            return;
        }
        self.total.add(delta);
        if !self.days.contains_key(&today) {
            // A new day: the oldest go.
            let oldest = today - time::Duration::days(DAYS_KEPT);
            self.days.retain(|day, _| *day > oldest);
        }
        self.days.entry(today).or_default().add(delta);
        if let Some((_, moved, _)) = &mut self.in_period {
            moved.add(delta);
        }
    }

    /// The bytes of `period` that holds `today`.
    fn used(&self, period: BudgetPeriod, today: Date) -> Moved {
        let mut used = Moved::default();
        for (day, moved) in &self.days {
            let within = match period {
                BudgetPeriod::Day => *day == today,
                BudgetPeriod::Month => day.year() == today.year() && day.month() == today.month(),
            };
            if within {
                used.add(*moved);
            }
        }
        used
    }

    /// The warning of the highest share of `budget` passed since the last one of its period.
    fn warning(&mut self, budget: Budget, today: Date, now: Instant) -> Option<BudgetWarning> {
        let key = period_key(budget.period, today);
        if self
            .in_period
            .as_ref()
            .is_none_or(|(held, ..)| *held != key)
        {
            self.in_period = Some((key.clone(), Moved::default(), now));
        }
        let used = self.used(budget.period, today).both();
        let share = u128::from(used) * 100 / u128::from(budget.bytes.max(1));
        let warned = match &self.warned {
            Some((period, share)) if *period == key => *share,
            _ => 0,
        };
        let passed = BUDGET_WARNINGS
            .into_iter()
            .filter(|&mark| u128::from(mark) <= share && mark > warned)
            .max()?;
        self.warned = Some((key, passed));
        let text = format!(
            "network budget: {} of {} used this {} ({share} %, past {passed} %)",
            human_bytes(used),
            human_bytes(budget.bytes),
            match budget.period {
                BudgetPeriod::Day => "day (UTC)",
                BudgetPeriod::Month => "month (UTC)",
            },
        );
        Some(BudgetWarning {
            share: passed,
            text,
        })
    }
}

/// What [`Traffic::report`] gives `trvctl net`.
#[derive(Debug)]
pub(crate) struct NetView {
    pub(crate) players: Vec<PlayerView>,
    /// Connections not logged in yet.
    pub(crate) anonymous: u64,
    pub(crate) total: Moved,
    /// Bytes a second, over the last seconds.
    pub(crate) rate: Moved,
    pub(crate) today: Moved,
    pub(crate) day: Date,
    pub(crate) budget: Option<BudgetView>,
    pub(crate) uptime: Duration,
}

/// One player's connections in [`NetView`].
#[derive(Debug)]
pub(crate) struct PlayerView {
    pub(crate) account: AccountId,
    pub(crate) connections: u64,
    /// Its session's bytes.
    pub(crate) moved: Moved,
    /// Bytes a second, over the last seconds.
    pub(crate) rate: Moved,
    /// Its world connection's round trip and variation, in microseconds.
    pub(crate) tcp_rtt: Option<(u32, u32)>,
    /// What its sockets sent, and of it sent again ([`TcpSample`]).
    pub(crate) sent: u64,
    pub(crate) retransmitted: u64,
}

/// The budget in [`NetView`].
#[derive(Debug)]
pub(crate) struct BudgetView {
    pub(crate) budget: Budget,
    pub(crate) used: Moved,
    /// What the period ends at, at this run's average rate in it.
    pub(crate) projected: u64,
    pub(crate) ends: OffsetDateTime,
}

/// Bytes a second over `history`.
fn rate(history: &VecDeque<(Instant, Moved)>) -> Moved {
    let (Some((first, from)), Some((last, to))) = (history.front(), history.back()) else {
        return Moved::default();
    };
    let secs = last.saturating_duration_since(*first).as_secs_f64();
    if secs <= 0.0 {
        return Moved::default();
    }
    let moved = to.since(*from);
    Moved {
        read: (moved.read as f64 / secs) as u64,
        written: (moved.written as f64 / secs) as u64,
    }
}

fn push(history: &mut VecDeque<(Instant, Moved)>, now: Instant, moved: Moved) {
    history.push_back((now, moved));
    while history.len() > RATE_WINDOW + 1 {
        history.pop_front();
    }
}

fn sample(diag: &mut Diag, link: &Link) -> Option<TcpSample> {
    let (local, peer) = link.addresses?;
    match diag.query(local, peer) {
        Ok(sample) => sample,
        Err(error) => {
            debug!(%error, "a connection's TCP state could not be read");
            None
        }
    }
}

fn today() -> Date {
    OffsetDateTime::now_utc().date()
}

fn period_key(period: BudgetPeriod, today: Date) -> String {
    match period {
        BudgetPeriod::Day => format!("day {today}"),
        BudgetPeriod::Month => format!("month {}-{:02}", today.year(), u8::from(today.month())),
    }
}

/// When the period holding `today` ends.
fn period_end(period: BudgetPeriod, today: Date) -> OffsetDateTime {
    let next = match period {
        BudgetPeriod::Day => today.next_day(),
        BudgetPeriod::Month => {
            let (year, month) = match today.month() {
                Month::December => (today.year() + 1, Month::January),
                month => (today.year(), month.next()),
            };
            Date::from_calendar_date(year, month, 1).ok()
        }
    };
    next.map_or(OffsetDateTime::now_utc(), |day| day.midnight().assume_utc())
}

fn parse_day(text: &str) -> Option<Date> {
    let format = time::macros::format_description!("[year]-[month]-[day]");
    Date::parse(text, &format).ok()
}

/// `bytes` for a person: B, KiB, MiB or GiB with one decimal.
pub(crate) fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KiB", "MiB", "GiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn read_saved(file: &Path) -> Result<Option<Saved>, String> {
    match std::fs::read(file) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|error| error.to_string()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

fn write_saved(file: &Path, saved: &Saved) -> std::io::Result<()> {
    let bytes = serde_json::to_vec(saved).map_err(std::io::Error::other)?;
    let temporary = file.with_extension("json.new");
    std::fs::write(&temporary, bytes)?;
    std::fs::rename(&temporary, file)
}

/// The accounting's timer on `shared`'s tracker until shutdown (module docs): a fold every
/// second, the TCP state every [`TCP_EVERY`], a write every [`WRITE_EVERY`], and the budget's
/// warnings.
pub(crate) fn serve(shared: &Arc<Shared>) {
    let task_shared = Arc::clone(shared);
    shared.tracker.spawn(async move {
        let shared = task_shared;
        let mut diag = match Diag::open() {
            Ok(diag) => Some(diag),
            Err(error) => {
                info!(%error, "the kernel's socket diagnostics cannot be read: trvctl net shows no round trips");
                None
            }
        };
        let mut every = tokio::time::interval(Duration::from_secs(1));
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut folds: u64 = 0;
        loop {
            tokio::select! {
                () = shared.shutdown.cancelled() => break,
                _ = every.tick() => {}
            }
            folds += 1;
            let tcp = diag.as_mut().filter(|_| folds % TCP_EVERY == 1);
            if let Some(warning) = shared.traffic.fold(tcp, Instant::now()) {
                warn_admins(&shared, &warning);
            }
            if folds.is_multiple_of(WRITE_EVERY) {
                let traffic = Arc::clone(&shared.traffic);
                let _ = tokio::task::spawn_blocking(move || traffic.save()).await;
            }
        }
    });
}

/// The last fold and write, at shutdown, after the connections ended.
pub(crate) async fn finish(shared: &Arc<Shared>) {
    let traffic = Arc::clone(&shared.traffic);
    let _ = tokio::task::spawn_blocking(move || {
        traffic.fold(None, Instant::now());
        traffic.save();
    })
    .await;
}

/// A budget warning: to the log, the telemetry and the admins in game.
fn warn_admins(shared: &Shared, warning: &BudgetWarning) {
    warn!("{}", warning.text);
    let key = format!("budget_{}", warning.share);
    shared.telemetry.issue("pressure", &key);
    for account in shared.chat_accounts.ids() {
        if let Some(session) = shared.registry.in_world(account) {
            session.post_line(crate::protocol::system_line(session.id, &warning.text));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_budget_warns_once_at_each_share_it_passes_and_never_holds_back() {
        let budget = Budget {
            bytes: 1000,
            period: BudgetPeriod::Day,
        };
        let traffic = Traffic::new(Some(budget), None);
        let link = traffic.open(None, Role::World);
        link.set_account(AccountId(7));
        let now = Instant::now();
        let fold = |written: u64| {
            link.written.store(written, Ordering::Relaxed);
            traffic.fold(None, now)
        };
        assert_eq!(fold(100), None);
        assert_eq!(fold(500).map(|warning| warning.share), Some(50));
        assert_eq!(fold(600), None, "once a share");
        // Past two marks at once, the higher is told.
        let ninety = fold(950).expect("90 %");
        assert_eq!(ninety.share, 90);
        assert!(ninety.text.contains("950 B of 1000 B"), "{}", ninety.text);
        assert_eq!(fold(5000), None, "nothing past 90, and nothing held back");
        let view = traffic.report();
        assert_eq!(view.players.len(), 1);
        assert_eq!(view.players[0].moved.written, 5000);
        assert_eq!(view.budget.unwrap().used.written, 5000);
        // A closed connection's bytes stay in the totals.
        traffic.close(&link);
        assert_eq!(traffic.report().total.written, 5000);
    }

    /// A connection that closes while a fold reads the TCP state of the links it listed is
    /// counted once, by its close, and leaves no entry in the book.
    #[test]
    fn a_link_closed_during_a_fold_counts_once() {
        let traffic = Traffic::new(None, None);
        let link = traffic.open(None, Role::World);
        link.written.store(300, Ordering::Relaxed);
        let listed: Vec<_> = traffic
            .live()
            .into_iter()
            .map(|link| (link, None))
            .collect();
        traffic.close(&link);
        traffic.fold_links(listed, Instant::now());
        assert_eq!(traffic.report().total.written, 300);
        assert!(lock(&traffic.book).seen.is_empty());
    }
}

//! The login queue: with `limits.max_players`, a login that would pass the cap waits its turn on
//! the AS, its `AUTH_RESP1` and `AUTH_RESP2` sent and its follow-up in but its session not yet
//! made, as a login at a sign-up gate waits (`crate::signup`).
//!
//! What the client is told (FACT, the handlers of the 103-457 exe): `NM_REQUEST_NAME {0: 3}` shows
//! "LS: Added to Login Queue" (`FUN_1400fbbb0`), and `NM_LOGIN_QUEUE` "LS: Queue Position: {0}{1}"
//! under the loading screen, field 0 the place, field 2 above 0 with field 3 false the client's
//! own wait estimate (`FUN_1400fd3b0`, `FUN_1400fb420`). Every official login sends
//! `{0: 1, 2: -1}` in its first frame (OBSERVED, 5 of 5), before `NM_RECV_LOGIN`. A queued login
//! gets the same frame with its place, `NM_LOGIN_QUEUE` again whenever its place changes (ours:
//! looked at every [`LOOK`]), and `NM_RECV_LOGIN` once its turn comes; field 2 stays -1, no
//! estimate (ours).
//!
//! The queue is first come, first served. A login goes on at once while the queue is empty and
//! fewer than the cap are logged in or on their way in ([`LoginQueue::admit_now`]); staff,
//! `admin.chat_accounts` and an account that is logged in already (its new login replaces its
//! session) pass the queue (ours, as they pass the maintenance lock).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use libretrv_store::AccountId;
use tokio::time::MissedTickBehavior;
use tracing::info;

use crate::net::{Conn, ConnError};
use crate::protocol;
use crate::server::Shared;

/// How often a queued login looks at its place (ours).
const LOOK: Duration = Duration::from_secs(1);

/// The login queue (module docs).
pub(crate) struct LoginQueue {
    cap: Option<usize>,
    inner: Mutex<Line>,
}

#[derive(Default)]
struct Line {
    /// The next place's ticket.
    next: u64,
    /// The waiting logins' tickets, first first.
    waiting: VecDeque<u64>,
    /// Logins let through whose sessions are not made yet ([`Admission`]).
    admitting: usize,
}

/// A login's place in the queue, given up when dropped.
pub(crate) struct Place {
    queue: Arc<LoginQueue>,
    ticket: u64,
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut line = self.queue.line();
        line.waiting.retain(|&ticket| ticket != self.ticket);
    }
}

/// A login let through: it holds its seat until its session is made (or it ends), when dropped.
pub(crate) struct Admission {
    queue: Option<Arc<LoginQueue>>,
}

impl Admission {
    /// An admission that holds no seat: no cap, or a login that passes the queue.
    pub(crate) fn free() -> Self {
        Self { queue: None }
    }
}

impl Drop for Admission {
    fn drop(&mut self) {
        if let Some(queue) = &self.queue {
            let mut line = queue.line();
            line.admitting = line.admitting.saturating_sub(1);
        }
    }
}

impl LoginQueue {
    /// The queue of a server of at most `cap` players; `None` sets no cap and no queue.
    pub(crate) fn new(cap: Option<usize>) -> Self {
        Self {
            cap,
            inner: Mutex::new(Line::default()),
        }
    }

    fn line(&self) -> std::sync::MutexGuard<'_, Line> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The cap (`limits.max_players`).
    pub(crate) fn cap(&self) -> Option<usize> {
        self.cap
    }

    /// The logins waiting.
    pub(crate) fn waiting(&self) -> usize {
        self.line().waiting.len()
    }

    /// A login's admission at once, `live` sessions being made: while no cap is set, or the
    /// queue is empty and a seat is free; `None` when it must queue.
    pub(crate) fn admit_now(self: &Arc<Self>, live: usize) -> Option<Admission> {
        let Some(cap) = self.cap else {
            return Some(Admission::free());
        };
        let mut line = self.line();
        if !line.waiting.is_empty() || live + line.admitting >= cap {
            return None;
        }
        line.admitting += 1;
        Some(Admission {
            queue: Some(Arc::clone(self)),
        })
    }

    /// A place at the end of the queue.
    pub(crate) fn join(self: &Arc<Self>) -> Place {
        let mut line = self.line();
        let ticket = line.next;
        line.next += 1;
        line.waiting.push_back(ticket);
        Place {
            queue: Arc::clone(self),
            ticket,
        }
    }

    /// `place`'s turn, `live` sessions being made: its admission when it is first and a seat
    /// is free, else its place, from 1.
    pub(crate) fn turn(self: &Arc<Self>, place: &Place, live: usize) -> Result<Admission, usize> {
        let mut line = self.line();
        let at = line
            .waiting
            .iter()
            .position(|&ticket| ticket == place.ticket)
            .unwrap_or(0);
        let free = self.cap.is_none_or(|cap| live + line.admitting < cap);
        if at > 0 || !free {
            return Err(at + 1);
        }
        line.waiting.pop_front();
        line.admitting += 1;
        Ok(Admission {
            queue: Some(Arc::clone(self)),
        })
    }
}

/// Whether `account`'s login passes the queue: staff, `admin.chat_accounts`
/// (`crate::moderation::passes_lock`) or an account logged in already.
pub(crate) async fn passes(shared: &Arc<Shared>, account: AccountId) -> bool {
    if shared.registry.of_account(account).is_some() {
        return true;
    }
    let checking = Arc::clone(shared);
    shared
        .store
        .call(move |store| crate::moderation::passes_lock(&checking, store, account))
        .await
        .unwrap_or(false)
}

/// Sessions logged in or on their way in.
pub(crate) fn live(shared: &Shared) -> usize {
    shared.registry.live_sessions().len()
}

/// Waits `place`'s turn on `conn` (module docs): the queue's first frame with the place, the
/// place again as it changes, then, with `received`, `NM_RECV_LOGIN` (a sign-up gate after the
/// queue sends its own first frame). Keepalives go out and pings are answered meanwhile;
/// shutdown or the client's close end the wait.
pub(crate) async fn wait_turn(
    shared: &Arc<Shared>,
    conn: &mut Conn,
    connection: u64,
    place: Place,
    received: bool,
) -> Result<Admission, ConnError> {
    let queue = Arc::clone(&shared.queue);
    let mut shown = match queue.turn(&place, live(shared)) {
        Ok(admission) => {
            conn.send_frame(&protocol::queued(connection, 1)).await?;
            return finish(conn, connection, received, admission).await;
        }
        Err(at) => at,
    };
    conn.send_frame(&protocol::queued(connection, shown))
        .await?;
    info!(
        connection,
        place = shown,
        "a login waits in the login queue"
    );
    let mut keepalive = crate::signup::keepalive(shared);
    let mut look = tokio::time::interval(LOOK);
    look.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            () = shared.shutdown.cancelled() => return Err(ConnError::Ended("trvd is shutting down")),
            _ = keepalive.tick() => conn.send(&protocol::keepalive()).await?,
            _ = look.tick() => match queue.turn(&place, live(shared)) {
                Ok(admission) => {
                    info!(connection, "a queued login's turn came");
                    if shown != 1 {
                        conn.send(&protocol::queue_place(connection, 1)).await?;
                    }
                    return finish(conn, connection, received, admission).await;
                }
                Err(at) if at != shown => {
                    shown = at;
                    conn.send(&protocol::queue_place(connection, at)).await?;
                }
                Err(_) => {}
            },
            received = conn.recv() => crate::signup::answer_ping(conn, &received?).await?,
        }
    }
}

/// The turn's end: `NM_RECV_LOGIN` when `received`.
async fn finish(
    conn: &mut Conn,
    connection: u64,
    received: bool,
    admission: Admission,
) -> Result<Admission, ConnError> {
    if received {
        conn.send(&protocol::login_received(connection)).await?;
    }
    Ok(admission)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_queue_lets_logins_through_first_come_first_served() {
        let queue = Arc::new(LoginQueue::new(Some(2)));
        let first = queue.admit_now(0).expect("a free seat");
        let second = queue.admit_now(0).expect("the last free seat");
        assert!(queue.admit_now(0).is_none(), "both seats are being taken");
        drop((first, second));
        // The two sessions are made: the server is full.
        assert!(queue.admit_now(2).is_none());
        let (a, b) = (queue.join(), queue.join());
        assert_eq!(queue.turn(&b, 2).err(), Some(2));
        assert_eq!(queue.turn(&a, 2).err(), Some(1));
        // One leaves: the first in line goes, and a newcomer waits behind the second.
        let let_in = queue.turn(&a, 1).expect("a's turn");
        drop(a);
        assert!(
            queue.admit_now(1).is_none(),
            "b waits, and a holds the seat"
        );
        assert_eq!(queue.turn(&b, 1).err(), Some(1));
        drop(let_in);
        assert_eq!(queue.waiting(), 1);
        drop(b);
        assert_eq!(queue.waiting(), 0);
        assert!(queue.admit_now(1).is_some());
        assert!(Arc::new(LoginQueue::new(None)).admit_now(1_000).is_some());
    }
}

//! Service-manager notifications (`sd_notify`): `READY=1` once every listener is bound,
//! `STATUS=` lines while starting and serving, `EXTEND_TIMEOUT_USEC=` while a slow start goes on
//! ([`StartGrace`]), `STOPPING=1` at shutdown.
//!
//! [`SystemdNotifier`] does nothing when `NOTIFY_SOCKET` is unset (trvd started by hand or in
//! tests). Failures to notify are logged at debug level and otherwise ignored.

use std::fmt;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use sd_notify::NotifyState;
use tracing::debug;

/// Receives trvd's lifecycle notifications.
pub trait Notifier: Send + Sync + 'static {
    /// Every listener is bound and trvd serves.
    fn ready(&self);
    /// A one-line status for `systemctl status`.
    fn status(&self, text: &str);
    /// Shutdown has begun.
    fn stopping(&self);
    /// The start goes on: give it `by` more before timing it out.
    fn extend_timeout(&self, by: Duration) {
        let _ = by;
    }
}

/// How much more start time each of [`StartGrace`]'s notifications asks for, how often it sends
/// one, and for how long at most.
pub const START_EXTENSION: Duration = Duration::from_secs(30);
const START_EXTEND_EVERY: Duration = Duration::from_secs(10);
const START_GRACE_MAX: Duration = Duration::from_secs(600);

/// Asks the service manager for more start time every 10 s until dropped, for 10 minutes at most.
/// A cold start on a small machine (a Raspberry Pi 4 on an SD card) takes about a minute, close
/// to systemd's default start timeout of 90 s; a start that hangs is still timed out, at the
/// latest 10 minutes and 30 s in.
pub struct StartGrace {
    stop: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl StartGrace {
    /// Starts asking through `notifier`.
    pub fn start(notifier: Arc<dyn Notifier>) -> Self {
        Self::every(notifier, START_EXTEND_EVERY, START_GRACE_MAX)
    }

    fn every(notifier: Arc<dyn Notifier>, period: Duration, most: Duration) -> Self {
        let (stop, stopped) = mpsc::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("trvd-start-grace".to_owned())
            .spawn(move || {
                let until = std::time::Instant::now() + most;
                while let Err(RecvTimeoutError::Timeout) = stopped.recv_timeout(period) {
                    if std::time::Instant::now() >= until {
                        return;
                    }
                    notifier.extend_timeout(START_EXTENSION);
                }
            });
        if let Err(error) = &thread {
            debug!(%error, "cannot start the start-timeout notifier");
        }
        Self {
            stop: Some(stop),
            thread: thread.ok(),
        }
    }
}

impl Drop for StartGrace {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl fmt::Debug for StartGrace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StartGrace").finish_non_exhaustive()
    }
}

/// Sends notifications to systemd through `NOTIFY_SOCKET`.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemdNotifier;

impl SystemdNotifier {
    fn send(state: &[NotifyState<'_>]) {
        if let Err(error) = sd_notify::notify(state) {
            debug!(%error, "sd_notify failed");
        }
    }
}

impl Notifier for SystemdNotifier {
    fn ready(&self) {
        Self::send(&[NotifyState::Ready]);
    }

    fn status(&self, text: &str) {
        // One line: systemd reads the datagram as newline-separated assignments.
        let line: String = text.chars().filter(|c| !c.is_control()).collect();
        Self::send(&[NotifyState::Status(&line)]);
    }

    fn stopping(&self) {
        Self::send(&[NotifyState::Stopping]);
    }

    fn extend_timeout(&self, by: Duration) {
        let usec = u32::try_from(by.as_micros()).unwrap_or(u32::MAX);
        Self::send(&[NotifyState::ExtendTimeoutUsec(usec)]);
    }
}

/// Ignores every notification.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoopNotifier;

impl Notifier for NoopNotifier {
    fn ready(&self) {}
    fn status(&self, _text: &str) {}
    fn stopping(&self) {}
}

/// One notification, as [`RecordingNotifier`] keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notification {
    /// `READY=1`.
    Ready,
    /// `STATUS=...`.
    Status(String),
    /// `STOPPING=1`.
    Stopping,
    /// `EXTEND_TIMEOUT_USEC=`.
    ExtendTimeout(Duration),
}

/// Keeps every notification in order, for tests.
#[derive(Default)]
pub struct RecordingNotifier {
    seen: Mutex<Vec<Notification>>,
}

impl RecordingNotifier {
    /// The notifications so far.
    #[must_use]
    pub fn seen(&self) -> Vec<Notification> {
        crate::net::lock(&self.seen).clone()
    }
}

impl fmt::Debug for RecordingNotifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecordingNotifier")
            .field("seen", &self.seen())
            .finish()
    }
}

impl Notifier for RecordingNotifier {
    fn ready(&self) {
        crate::net::lock(&self.seen).push(Notification::Ready);
    }

    fn status(&self, text: &str) {
        crate::net::lock(&self.seen).push(Notification::Status(text.to_owned()));
    }

    fn stopping(&self) {
        crate::net::lock(&self.seen).push(Notification::Stopping);
    }

    fn extend_timeout(&self, by: Duration) {
        crate::net::lock(&self.seen).push(Notification::ExtendTimeout(by));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_start_asks_for_more_time_until_it_ends() {
        let notifier = Arc::new(RecordingNotifier::default());
        let ms = Duration::from_millis;
        let grace = StartGrace::every(notifier.clone(), ms(5), ms(10_000));
        let deadline = std::time::Instant::now() + ms(5_000);
        while notifier.seen().len() < 2 && std::time::Instant::now() < deadline {
            std::thread::sleep(ms(5));
        }
        drop(grace);
        let asked = notifier.seen().len();
        assert!(asked >= 2, "{asked}");
        assert!(
            notifier
                .seen()
                .iter()
                .all(|seen| *seen == Notification::ExtendTimeout(START_EXTENSION))
        );
        std::thread::sleep(ms(20));
        assert_eq!(notifier.seen().len(), asked);
        // A start that hangs is not given time for ever.
        let notifier = Arc::new(RecordingNotifier::default());
        let _grace = StartGrace::every(notifier.clone(), ms(5), ms(20));
        std::thread::sleep(ms(80));
        let asked = notifier.seen().len();
        assert!(asked <= 4, "{asked}");
        std::thread::sleep(ms(40));
        assert_eq!(notifier.seen().len(), asked);
    }
}

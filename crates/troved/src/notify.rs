//! Service-manager notifications (`sd_notify`): `READY=1` once every listener is bound,
//! `STATUS=` lines while starting and serving, `STOPPING=1` at shutdown.
//!
//! [`SystemdNotifier`] does nothing when `NOTIFY_SOCKET` is unset (troved started by hand or in
//! tests). Failures to notify are logged at debug level and otherwise ignored.

use std::fmt;
use std::sync::Mutex;

use sd_notify::NotifyState;
use tracing::debug;

/// Receives troved's lifecycle notifications.
pub trait Notifier: Send + Sync + 'static {
    /// Every listener is bound and troved serves.
    fn ready(&self);
    /// A one-line status for `systemctl status`.
    fn status(&self, text: &str);
    /// Shutdown has begun.
    fn stopping(&self);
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
}

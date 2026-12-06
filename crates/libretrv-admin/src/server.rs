//! The admin endpoint: socket creation, access control and dispatch to an [`AdminBackend`].

use std::fs;
use std::future::Future;
use std::io;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, PermissionsExt};
use std::os::unix::net as std_unix;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::net::unix::OwnedWriteHalf;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::watch;
use tokio::task::{JoinError, JoinSet};
use tracing::{debug, error, info, warn};

use crate::access::{Access, AccessPolicy, Role};
use crate::request::{METHODS, Request};
use crate::results::RoleInfo;
use crate::wire::{
    AdminError, LineRead, MAX_LINE_BYTES, Response, decode_request, encode_response,
    read_line_capped,
};

/// Default path of trvd's admin socket.
pub const DEFAULT_SOCKET_PATH: &str = "/run/trvd/admin.sock";

/// Default path of trvd's moderator socket (`admin.mod_socket`).
pub const DEFAULT_MOD_SOCKET_PATH: &str = "/run/trvd/mod.sock";

/// Mode of the admin socket: owner and group may connect, nobody else.
pub const SOCKET_MODE: u32 = 0o660;

/// How long [`serve`] waits for busy connections after shutdown before aborting them.
pub const SHUTDOWN_GRACE: Duration = Duration::from_secs(10);

const ACCEPT_BACKOFF: Duration = Duration::from_millis(100);

/// The process on the other end of an admin connection, as reported by the kernel
/// (`SO_PEERCRED`: effective ids at connect time). Never taken from the request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Actor {
    /// Effective uid.
    pub uid: u32,
    /// Effective gid.
    pub gid: u32,
    /// Process id; `None` when the kernel cannot name one (e.g. a peer in another pid namespace).
    pub pid: Option<i32>,
}

impl Actor {
    /// Reads the peer credentials of a connected socket.
    ///
    /// # Errors
    ///
    /// When the kernel refuses `SO_PEERCRED`.
    pub(crate) fn of_peer(stream: &UnixStream) -> io::Result<Self> {
        let cred = stream.peer_cred()?;
        Ok(Self {
            uid: cred.uid(),
            gid: cred.gid(),
            pid: cred.pid().filter(|pid| *pid > 0),
        })
    }
}

/// trvd's side of the admin endpoint.
///
/// [`serve`] passes only requests that decoded and passed [`Request::validate`], from peers its
/// [`AccessPolicy`] admitted. The backend checks existence and state transitions, makes the
/// change, and writes an audit row (`actor.uid`, `actor.pid`, [`Request::method`], target by
/// local id) for every request where [`Request::is_mutating`] is true, ideally in the same
/// transaction as the change. Each request runs in a task of its own, so it is not cancelled
/// halfway when its client disconnects or when [`serve`] stops waiting for a busy connection
/// after [`SHUTDOWN_GRACE`]; only shutting the runtime down drops it.
pub trait AdminBackend: Send + Sync + 'static {
    /// Handles one request; returns the method's result type, serialized with [`to_result`].
    fn handle(
        &self,
        actor: Actor,
        request: Request,
    ) -> impl Future<Output = Result<Value, AdminError>> + Send;
}

/// Serializes a typed result for [`AdminBackend::handle`].
///
/// # Errors
///
/// An [`AdminError::INTERNAL`] error when the value cannot be represented as JSON.
pub fn to_result<T: Serialize + ?Sized>(value: &T) -> Result<Value, AdminError> {
    serde_json::to_value(value)
        .map_err(|error| AdminError::internal(format!("result could not be encoded: {error}")))
}

/// Serves admin connections on `listener` until `shutdown` completes.
///
/// Every connection is checked once against `policy`; a refused peer gets an
/// [`AdminError::FORBIDDEN`] answer to each request. Requests on a connection are handled in
/// order, one at a time. A malformed line gets an error response and the connection stays
/// usable; a line over [`MAX_LINE_BYTES`] gets an error response and closes the connection.
/// After `shutdown`, idle connections close at once and busy ones after their current request,
/// within [`SHUTDOWN_GRACE`].
///
/// Requests are logged by method and actor only, never with their parameters or results.
///
/// # Errors
///
/// Only when the listener itself is unusable; transient accept failures (such as running out of
/// file descriptors) are logged and retried.
pub async fn serve<B, F>(
    listener: UnixListener,
    backend: Arc<B>,
    policy: AccessPolicy,
    shutdown: F,
) -> io::Result<()>
where
    B: AdminBackend,
    F: Future<Output = ()>,
{
    let (stop_tx, stop_rx) = watch::channel(false);
    let mut connections = JoinSet::new();
    let mut shutdown = std::pin::pin!(shutdown);
    let outcome = loop {
        tokio::select! {
            () = &mut shutdown => break Ok(()),
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => {
                    connections.spawn(connection(
                        stream,
                        Arc::clone(&backend),
                        policy,
                        stop_rx.clone(),
                    ));
                }
                Err(error) if is_fatal_accept_error(&error) => break Err(error),
                Err(error) => {
                    warn!(%error, "admin endpoint: accept failed, retrying");
                    tokio::time::sleep(ACCEPT_BACKOFF).await;
                }
            },
            Some(joined) = connections.join_next(), if !connections.is_empty() => {
                log_join(joined);
            }
        }
    };
    drop(listener);
    stop_tx.send_replace(true);
    let drained = tokio::time::timeout(SHUTDOWN_GRACE, async {
        while let Some(joined) = connections.join_next().await {
            log_join(joined);
        }
    })
    .await;
    if drained.is_err() {
        warn!(
            remaining = connections.len(),
            "admin endpoint: connections still busy after the grace period, aborting them"
        );
        connections.shutdown().await;
    }
    outcome
}

/// Accept errors that mean the listener itself is broken: EBADF, EINVAL, ENOTSOCK, EOPNOTSUPP.
fn is_fatal_accept_error(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(9 | 22 | 88 | 95))
}

fn log_join(joined: Result<(), JoinError>) {
    if let Err(join_error) = joined
        && join_error.is_panic()
    {
        error!("admin endpoint: a connection task panicked");
    }
}

async fn connection<B: AdminBackend>(
    stream: UnixStream,
    backend: Arc<B>,
    policy: AccessPolicy,
    mut stop: watch::Receiver<bool>,
) {
    let actor = match Actor::of_peer(&stream) {
        Ok(actor) => actor,
        Err(error) => {
            warn!(%error, "admin endpoint: cannot read peer credentials, closing");
            return;
        }
    };
    let access = policy.check(&actor).await;
    if access.is_granted() {
        debug!(uid = actor.uid, gid = actor.gid, pid = ?actor.pid, ?access, "admin connection");
    } else {
        warn!(
            uid = actor.uid,
            gid = actor.gid,
            pid = ?actor.pid,
            ?access,
            "admin connection refused by the access policy"
        );
    }

    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);
    let mut line = Vec::new();
    loop {
        if *stop.borrow() {
            break;
        }
        let read = tokio::select! {
            biased;
            _ = stop.changed() => break,
            read = read_line_capped(&mut reader, &mut line, MAX_LINE_BYTES) => read,
        };
        let response = match read {
            Ok(LineRead::Line) if line.iter().all(u8::is_ascii_whitespace) => continue,
            Ok(LineRead::Line) => respond(&backend, actor, access, policy.role(), &line).await,
            Ok(LineRead::TooLong) => {
                warn!(
                    uid = actor.uid,
                    pid = ?actor.pid,
                    "admin request line over {MAX_LINE_BYTES} bytes, closing the connection"
                );
                let error = AdminError::invalid_request(format!(
                    "request line exceeds {MAX_LINE_BYTES} bytes"
                ));
                if let Err(error) =
                    write_response(&mut write_half, &Response::error(None, error)).await
                {
                    debug!(%error, "admin connection: write failed");
                }
                break;
            }
            Ok(LineRead::Eof) => break,
            Err(error) => {
                debug!(%error, "admin connection: read failed");
                break;
            }
        };
        if let Err(error) = write_response(&mut write_half, &response).await {
            debug!(%error, "admin connection: write failed");
            break;
        }
    }
}

async fn respond<B: AdminBackend>(
    backend: &Arc<B>,
    actor: Actor,
    access: Access,
    role: Role,
    line: &[u8],
) -> Response {
    let (id, request) = match decode_request(line) {
        Ok(decoded) => decoded,
        Err(rejected) => {
            debug!(
                uid = actor.uid,
                code = rejected.error.code,
                "malformed admin request"
            );
            return Response::error(rejected.id, rejected.error);
        }
    };
    let method = request.method();
    if !access.is_granted() {
        return Response::error(Some(id), refusal(actor, access));
    }
    if !role.allows(method) {
        debug!(
            uid = actor.uid,
            method, "a moderator's request for an admin method"
        );
        return Response::error(
            Some(id),
            AdminError::forbidden(format!(
                "{method} is for admins; the moderator socket serves moderation alone"
            )),
        );
    }
    if let Request::AdminRole = request {
        let methods = METHODS.iter().filter(|method| role.allows(method));
        let info = RoleInfo {
            role,
            methods: methods.map(|method| (*method).to_owned()).collect(),
        };
        return Response {
            id: Some(id),
            outcome: to_result(&info).into(),
        };
    }
    let mutating = request.is_mutating();
    let task_backend = Arc::clone(backend);
    let outcome = match tokio::spawn(async move { task_backend.handle(actor, request).await }).await
    {
        Ok(outcome) => outcome,
        Err(join_error) => {
            error!(
                method,
                panicked = join_error.is_panic(),
                "admin request task failed"
            );
            Err(AdminError::internal(
                "the request failed inside trvd; see its log",
            ))
        }
    };
    let error_code = outcome.as_ref().err().map(|error| error.code);
    if mutating {
        info!(uid = actor.uid, pid = ?actor.pid, method, ?error_code, "admin request");
    } else {
        debug!(uid = actor.uid, pid = ?actor.pid, method, ?error_code, "admin request");
    }
    Response {
        id: Some(id),
        outcome: outcome.into(),
    }
}

/// The answer to every request of a peer the access policy refused.
fn refusal(actor: Actor, access: Access) -> AdminError {
    if access == Access::Undeterminable {
        // Usually an admin-group member whose /proc entry trvd cannot read (hidepid=,
        // ProtectProc=invisible) or a peer in another pid namespace.
        AdminError::forbidden(format!(
            "uid {} may not use the admin endpoint: trvd could not verify its group membership",
            actor.uid
        ))
    } else {
        AdminError::forbidden(format!(
            "uid {} may not use the admin endpoint (root, trvd's user or the admin group only)",
            actor.uid
        ))
    }
}

async fn write_response(writer: &mut OwnedWriteHalf, response: &Response) -> io::Result<()> {
    writer.write_all(&encode_response(response)).await?;
    writer.flush().await
}

/// Creates the admin socket at `path` with mode [`SOCKET_MODE`], owned by `group` if given, and
/// returns its listener.
///
/// The socket is bound inside a private (0700) staging directory next to `path`, given its mode
/// and group there, and then renamed into place, so it is never reachable with looser
/// permissions whatever the umask. An existing file at `path` is replaced only if it is a socket
/// nobody listens on (a stale one); a live socket or any other kind of file is an error.
/// Changing the group requires root or membership in that group.
///
/// # Errors
///
/// When `path` is taken, the parent directory is not writable, or the group change is refused.
///
/// # Panics
///
/// Like [`UnixListener::bind`], panics when called outside a Tokio runtime with I/O enabled.
pub fn bind_admin_socket(path: &Path, group: Option<u32>) -> io::Result<UnixListener> {
    check_existing_socket(path)?;
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let staging = create_staging_dir(parent)?;
    let staged = staging.join("s");
    let bound = bind_restricted(&staged, group).and_then(|listener| {
        fs::rename(&staged, path)?;
        Ok(listener)
    });
    if bound.is_err() {
        // Best effort: the staged socket may not exist if binding failed.
        let _ = fs::remove_file(&staged);
    }
    if let Err(error) = fs::remove_dir(&staging) {
        warn!(%error, dir = %staging.display(), "could not remove the admin socket staging directory");
    }
    let listener = bound?;
    listener.set_nonblocking(true)?;
    UnixListener::from_std(listener)
}

fn bind_restricted(path: &Path, group: Option<u32>) -> io::Result<std_unix::UnixListener> {
    let listener = std_unix::UnixListener::bind(path)?;
    if let Some(gid) = group {
        std::os::unix::fs::chown(path, None, Some(gid))?;
    }
    fs::set_permissions(path, fs::Permissions::from_mode(SOCKET_MODE))?;
    Ok(listener)
}

fn check_existing_socket(path: &Path) -> io::Result<()> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if !metadata.file_type().is_socket() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!(
                "{} exists and is not a socket; refusing to replace it",
                path.display()
            ),
        ));
    }
    match std_unix::UnixStream::connect(path) {
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AddrInUse,
            format!("{} is in use by a running server", path.display()),
        )),
        Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => Ok(()),
        Err(error) => Err(io::Error::new(
            error.kind(),
            format!(
                "cannot tell whether {} is a stale socket: {error}",
                path.display()
            ),
        )),
    }
}

fn create_staging_dir(parent: &Path) -> io::Result<PathBuf> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let pid = std::process::id();
    for _ in 0..16 {
        let dir = parent.join(format!(
            ".adm-{pid}-{}",
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => return Ok(dir),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        format!(
            "could not create a staging directory for the admin socket in {}",
            parent.display()
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusals_explain_why() {
        let actor = Actor {
            uid: 1001,
            gid: 1001,
            pid: Some(4242),
        };
        let denied = refusal(actor, Access::Denied);
        assert_eq!(denied.code, AdminError::FORBIDDEN);
        assert!(denied.message.contains("admin group only"), "{denied}");
        let unknown = refusal(actor, Access::Undeterminable);
        assert_eq!(unknown.code, AdminError::FORBIDDEN);
        assert!(
            unknown
                .message
                .contains("could not verify its group membership"),
            "{unknown}"
        );
    }

    #[test]
    fn only_a_broken_listener_stops_accepting() {
        for errno in [9, 22, 88, 95] {
            assert!(is_fatal_accept_error(&io::Error::from_raw_os_error(errno)));
        }
        // EMFILE, ENFILE, ECONNABORTED, ENOMEM, ENOBUFS: retried.
        for errno in [24, 23, 103, 12, 105] {
            assert!(!is_fatal_accept_error(&io::Error::from_raw_os_error(errno)));
        }
    }
}

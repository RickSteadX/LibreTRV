//! End-to-end tests of the admin endpoint over real Unix sockets in a temporary directory.

use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use libretrv_admin::results::{AccountSummary, ServerStatus};
use libretrv_admin::{
    AccessPolicy, AccountAllowParams, AccountId, AccountParams, AccountRef, Actor, AdminBackend,
    AdminClient, AdminError, AuditTailParams, ClientError, GlyphAccountId, ImportSkipParams,
    ImportState, MAX_LINE_BYTES, Request, SOCKET_MODE, bind_admin_socket, serve, to_result,
};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::{Semaphore, oneshot};
use tokio::task::JoinHandle;

const TIMEOUT: Duration = Duration::from_secs(10);

/// Backend that records what it was asked and answers a few methods.
#[derive(Default)]
struct Fake {
    seen: Mutex<Vec<(Actor, Request)>>,
}

impl Fake {
    fn seen(&self) -> Vec<(Actor, Request)> {
        self.seen.lock().unwrap().clone()
    }
}

impl AdminBackend for Fake {
    async fn handle(&self, actor: Actor, request: Request) -> Result<Value, AdminError> {
        self.seen.lock().unwrap().push((actor, request.clone()));
        match request {
            Request::Status => to_result(&ServerStatus {
                version: "0.1.0".to_owned(),
                uptime_s: 12,
                build_profile: Some("STABLE-103-455-A-339046".to_owned()),
                roles: vec!["admin".to_owned()],
                sessions: vec![],
            }),
            Request::AccountAllow(params) => to_result(&AccountSummary {
                id: AccountId(1),
                label: params.display_name.map(|name| name.to_string()),
                masked_glyph_id: params.glyph_account_id.masked(),
                allowed: true,
                import_state: ImportState::Never,
                imported_at: None,
                login: None,
            }),
            Request::AccountDeny(params) => Err(AdminError::not_found(format!(
                "account {} does not exist",
                params.account
            ))),
            Request::AuditTail(params) => to_result(&json!({ "n": params.n })),
            other => Err(AdminError::internal(format!(
                "fake backend does not handle {}",
                other.method()
            ))),
        }
    }
}

/// Backend whose requests wait until the test opens a gate, one permit per request.
struct Gated {
    /// One permit per request that reached the backend.
    entered: Semaphore,
    /// Opened by the test.
    gate: Semaphore,
    /// One permit per request that ran to completion.
    finished: Semaphore,
}

impl Gated {
    fn new() -> Self {
        Self {
            entered: Semaphore::new(0),
            gate: Semaphore::new(0),
            finished: Semaphore::new(0),
        }
    }
}

impl AdminBackend for Gated {
    async fn handle(&self, _actor: Actor, _request: Request) -> Result<Value, AdminError> {
        self.entered.add_permits(1);
        self.gate
            .acquire()
            .await
            .map_err(|_| AdminError::internal("gate closed"))?
            .forget();
        self.finished.add_permits(1);
        to_result(&"done")
    }
}

/// Serves `backend` on a fresh socket; returns the directory (keep it alive), the socket path,
/// the shutdown trigger and the serve task.
fn serve_in_tempdir<B: AdminBackend>(
    backend: Arc<B>,
) -> (
    TempDir,
    PathBuf,
    oneshot::Sender<()>,
    JoinHandle<std::io::Result<()>>,
) {
    let dir = short_tempdir();
    let socket = dir.path().join("admin.sock");
    let listener = bind_admin_socket(&socket, None).unwrap();
    let (stop, stopped) = oneshot::channel::<()>();
    let task = tokio::spawn(serve(
        listener,
        backend,
        AccessPolicy::for_current_process(None).unwrap(),
        async {
            let _ = stopped.await;
        },
    ));
    (dir, socket, stop, task)
}

async fn take_permit(semaphore: &Semaphore) {
    tokio::time::timeout(TIMEOUT, semaphore.acquire())
        .await
        .expect("timed out waiting for the backend")
        .unwrap()
        .forget();
}

struct Server {
    _dir: TempDir,
    socket: PathBuf,
    backend: Arc<Fake>,
    stop: Option<oneshot::Sender<()>>,
    task: JoinHandle<std::io::Result<()>>,
}

impl Server {
    async fn start(policy: AccessPolicy) -> Self {
        let dir = short_tempdir();
        let socket = dir.path().join("admin.sock");
        let listener = bind_admin_socket(&socket, None).unwrap();
        let backend = Arc::new(Fake::default());
        let (stop, stopped) = oneshot::channel::<()>();
        let task = tokio::spawn(serve(listener, Arc::clone(&backend), policy, async {
            let _ = stopped.await;
        }));
        Self {
            _dir: dir,
            socket,
            backend,
            stop: Some(stop),
            task,
        }
    }

    async fn start_open() -> Self {
        Self::start(AccessPolicy::for_current_process(None).unwrap()).await
    }

    async fn client(&self) -> AdminClient {
        AdminClient::connect(&self.socket).await.unwrap()
    }

    async fn raw(
        &self,
    ) -> (
        BufReader<tokio::net::unix::OwnedReadHalf>,
        tokio::net::unix::OwnedWriteHalf,
    ) {
        let (read, write) = UnixStream::connect(&self.socket)
            .await
            .unwrap()
            .into_split();
        (BufReader::new(read), write)
    }

    async fn stop(mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        tokio::time::timeout(TIMEOUT, &mut self.task)
            .await
            .expect("serve did not stop in time")
            .unwrap()
            .unwrap();
    }
}

/// Unix socket paths are limited to 108 bytes, so keep test directories short.
fn short_tempdir() -> TempDir {
    let base = std::env::temp_dir();
    if base.as_os_str().len() <= 60 {
        tempfile::Builder::new()
            .prefix("tadm")
            .tempdir_in(base)
            .unwrap()
    } else {
        tempfile::Builder::new()
            .prefix("tadm")
            .tempdir_in("/tmp")
            .unwrap()
    }
}

/// Our uid and gid as the kernel records them on files we create.
fn own_ids(dir: &Path) -> (u32, u32) {
    let metadata = std::fs::metadata(dir).unwrap();
    (metadata.uid(), metadata.gid())
}

/// Our supplementary groups, from /proc/self/status.
fn own_groups() -> Vec<u32> {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    status
        .lines()
        .find_map(|line| line.strip_prefix("Groups:"))
        .unwrap_or_default()
        .split_whitespace()
        .map(|id| id.parse().unwrap())
        .collect()
}

fn allow(glyph_id: &str) -> Request {
    Request::AccountAllow(AccountAllowParams {
        glyph_account_id: GlyphAccountId::new(glyph_id).unwrap(),
        display_name: Some("Rick".parse().unwrap()),
    })
}

async fn read_json(reader: &mut BufReader<tokio::net::unix::OwnedReadHalf>) -> Value {
    let mut line = String::new();
    let n = tokio::time::timeout(TIMEOUT, reader.read_line(&mut line))
        .await
        .unwrap()
        .unwrap();
    assert!(n > 0, "connection closed before a response");
    serde_json::from_str(&line).unwrap()
}

#[tokio::test]
async fn dispatches_requests_with_the_kernel_reported_actor() {
    let server = Server::start_open().await;
    let mut client = server.client().await;

    let status: ServerStatus = client.call_as(&Request::Status).await.unwrap();
    assert_eq!(status.uptime_s, 12);

    let summary: AccountSummary = client.call_as(&allow("12345678")).await.unwrap();
    assert_eq!(summary.masked_glyph_id, "***678");
    assert_eq!(summary.label.as_deref(), Some("Rick"));

    let seen = server.backend.seen();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[0].1, Request::Status);
    assert_eq!(seen[1].1, allow("12345678"));

    let (uid, gid) = own_ids(server.socket.parent().unwrap());
    for (actor, _) in &seen {
        assert_eq!(actor.uid, uid);
        assert_eq!(actor.gid, gid);
        assert_eq!(actor.pid, Some(i32::try_from(std::process::id()).unwrap()));
    }
    server.stop().await;
}

#[tokio::test]
async fn backend_errors_reach_the_client_and_keep_the_connection() {
    let server = Server::start_open().await;
    let mut client = server.client().await;

    let deny = Request::AccountDeny(AccountParams {
        account: AccountRef::Id(AccountId(99)),
    });
    let error = client.call(&deny).await.unwrap_err();
    let rpc = error.rpc().expect("an RPC error");
    assert_eq!(rpc.code, AdminError::NOT_FOUND);
    assert_eq!(rpc.message, "account #99 does not exist");

    let error = client.call(&Request::WorldList).await.unwrap_err();
    assert_eq!(error.rpc().unwrap().code, AdminError::INTERNAL);

    assert!(client.call(&Request::Status).await.is_ok());
    server.stop().await;
}

#[tokio::test]
async fn malformed_lines_get_errors_and_the_connection_stays_usable() {
    let server = Server::start_open().await;
    let (mut reader, mut writer) = server.raw().await;

    writer.write_all(b"{this is not json\n").await.unwrap();
    let response = read_json(&mut reader).await;
    assert_eq!(response["id"], Value::Null);
    assert_eq!(response["error"]["code"], json!(AdminError::PARSE_ERROR));

    writer.write_all(b"\n   \n").await.unwrap(); // blank lines are skipped
    writer
        .write_all(b"{\"id\": 5, \"method\": \"no.such\"}\n")
        .await
        .unwrap();
    let response = read_json(&mut reader).await;
    assert_eq!(response["id"], json!(5));
    assert_eq!(response["error"]["code"], json!(AdminError::UNKNOWN_METHOD));

    writer
        .write_all(b"{\"id\": 6, \"method\": \"account.deny\", \"params\": {}}\n")
        .await
        .unwrap();
    let response = read_json(&mut reader).await;
    assert_eq!(response["id"], json!(6));
    assert_eq!(response["error"]["code"], json!(AdminError::INVALID_PARAMS));

    writer
        .write_all(b"{\"id\": 7, \"method\": \"status\"}\n")
        .await
        .unwrap();
    let response = read_json(&mut reader).await;
    assert_eq!(response["id"], json!(7));
    assert_eq!(response["result"]["version"], json!("0.1.0"));

    // Only the valid request reached the backend.
    assert_eq!(server.backend.seen().len(), 1);
    server.stop().await;
}

#[tokio::test]
async fn import_skip_without_confirm_never_reaches_the_backend() {
    let server = Server::start_open().await;
    let (mut reader, mut writer) = server.raw().await;

    writer
        .write_all(
            b"{\"id\": 1, \"method\": \"import.skip\", \"params\": {\"account\": 3, \"confirm\": false}}\n",
        )
        .await
        .unwrap();
    let response = read_json(&mut reader).await;
    assert_eq!(response["id"], json!(1));
    assert_eq!(response["error"]["code"], json!(AdminError::INVALID_PARAMS));
    assert!(
        response["error"]["message"]
            .as_str()
            .unwrap()
            .contains("confirm"),
        "{response}"
    );
    assert!(server.backend.seen().is_empty());

    writer
        .write_all(
            b"{\"id\": 2, \"method\": \"import.skip\", \"params\": {\"account\": 3, \"confirm\": true}}\n",
        )
        .await
        .unwrap();
    let response = read_json(&mut reader).await;
    assert_eq!(response["id"], json!(2));
    // The fake backend does not implement it; what matters is that the request arrived intact.
    assert_eq!(response["error"]["code"], json!(AdminError::INTERNAL));
    let seen = server.backend.seen();
    assert_eq!(seen.len(), 1);
    assert_eq!(
        seen[0].1,
        Request::ImportSkip(ImportSkipParams {
            account: AccountRef::Id(AccountId(3)),
            confirm: true,
        })
    );
    assert!(seen[0].1.is_mutating());
    server.stop().await;
}

#[tokio::test]
async fn pipelined_requests_are_answered_in_order() {
    let server = Server::start_open().await;
    let (mut reader, mut writer) = server.raw().await;
    let mut batch = Vec::new();
    for id in 1..=3_u64 {
        batch.extend_from_slice(
            format!(
                "{{\"id\": {id}, \"method\": \"audit.tail\", \"params\": {{\"n\": {}}}}}\n",
                id * 10
            )
            .as_bytes(),
        );
    }
    writer.write_all(&batch).await.unwrap();
    for id in 1..=3_u64 {
        let response = read_json(&mut reader).await;
        assert_eq!(response["id"], json!(id));
        assert_eq!(response["result"]["n"], json!(id * 10));
    }
    server.stop().await;
}

#[tokio::test]
async fn oversized_line_gets_an_error_then_the_connection_closes() {
    let server = Server::start_open().await;
    let (mut reader, mut writer) = server.raw().await;
    let flood = tokio::spawn(async move {
        // The server stops reading after the limit, so this write may fail; that is expected.
        let _ = writer.write_all(&vec![b'a'; MAX_LINE_BYTES + 1]).await;
        writer
    });

    let response = read_json(&mut reader).await;
    assert_eq!(response["id"], Value::Null);
    assert_eq!(
        response["error"]["code"],
        json!(AdminError::INVALID_REQUEST)
    );

    let mut rest = Vec::new();
    match tokio::time::timeout(TIMEOUT, reader.read_to_end(&mut rest))
        .await
        .unwrap()
    {
        Ok(n) => assert_eq!(n, 0, "nothing may follow the error"),
        Err(error) => assert_eq!(error.kind(), std::io::ErrorKind::ConnectionReset),
    }
    drop(flood.await.unwrap());
    assert!(server.backend.seen().is_empty());
    server.stop().await;
}

#[tokio::test]
async fn access_policy_refuses_other_users() {
    let dir = short_tempdir();
    let (uid, gid) = own_ids(dir.path());
    if uid == 0 {
        eprintln!("skipped: root is always admitted");
        return;
    }
    let groups = own_groups();
    let foreign_gid = (60_000..u32::MAX)
        .find(|candidate| *candidate != gid && !groups.contains(candidate))
        .unwrap();
    let server = Server::start(AccessPolicy::new(uid.wrapping_add(1), Some(foreign_gid))).await;
    let mut client = server.client().await;

    let error = client.call(&Request::Status).await.unwrap_err();
    assert_eq!(error.rpc().unwrap().code, AdminError::FORBIDDEN);
    // Mutating requests are refused the same way, and nothing reaches the backend.
    let error = client.call(&allow("12345678")).await.unwrap_err();
    assert_eq!(error.rpc().unwrap().code, AdminError::FORBIDDEN);
    assert!(server.backend.seen().is_empty());

    let policy_without_group = Server::start(AccessPolicy::new(uid.wrapping_add(1), None)).await;
    let mut client = policy_without_group.client().await;
    let error = client.call(&Request::Status).await.unwrap_err();
    assert_eq!(error.rpc().unwrap().code, AdminError::FORBIDDEN);

    server.stop().await;
    policy_without_group.stop().await;
}

#[tokio::test]
async fn admin_group_members_are_admitted() {
    let dir = short_tempdir();
    let (uid, gid) = own_ids(dir.path());

    // Effective gid matches the admin group.
    let server = Server::start(AccessPolicy::new(uid.wrapping_add(1), Some(gid))).await;
    let mut client = server.client().await;
    assert!(client.call(&Request::Status).await.is_ok());
    server.stop().await;

    // A supplementary group, found through /proc/<pid>/status.
    let Some(&supplementary) = own_groups().iter().find(|group| **group != gid) else {
        eprintln!("skipped supplementary-group case: no supplementary groups");
        return;
    };
    let server = Server::start(AccessPolicy::new(uid.wrapping_add(1), Some(supplementary))).await;
    let mut client = server.client().await;
    assert!(client.call(&Request::Status).await.is_ok());
    server.stop().await;
}

#[tokio::test]
async fn shutdown_closes_idle_connections() {
    let server = Server::start_open().await;
    let mut client = server.client().await;
    assert!(client.call(&Request::Status).await.is_ok());
    server.stop().await;
    match client.call(&Request::Status).await {
        Err(ClientError::Closed | ClientError::Io(_)) => {}
        other => panic!("expected a closed connection, got {other:?}"),
    }
    // A broken client refuses further calls.
    assert!(matches!(
        client.call(&Request::Status).await,
        Err(ClientError::Closed)
    ));
}

#[tokio::test]
async fn shutdown_lets_a_busy_request_finish_then_closes_its_connection() {
    let backend = Arc::new(Gated::new());
    let (_dir, socket, stop, mut task) = serve_in_tempdir(Arc::clone(&backend));
    let mut client = AdminClient::connect(&socket).await.unwrap();
    let call = tokio::spawn(async move {
        let result = client.call(&Request::WorldList).await;
        (client, result)
    });
    take_permit(&backend.entered).await;

    stop.send(()).unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        !task.is_finished(),
        "serve must wait for the busy connection"
    );

    backend.gate.add_permits(1);
    let (mut client, result) = tokio::time::timeout(TIMEOUT, call).await.unwrap().unwrap();
    assert_eq!(result.unwrap(), json!("done"));
    tokio::time::timeout(TIMEOUT, &mut task)
        .await
        .expect("serve did not stop after the busy request")
        .unwrap()
        .unwrap();
    assert!(matches!(
        client.call(&Request::Status).await,
        Err(ClientError::Closed | ClientError::Io(_))
    ));
}

#[tokio::test]
async fn a_client_that_disconnects_does_not_cancel_its_request() {
    let backend = Arc::new(Gated::new());
    let (_dir, socket, stop, task) = serve_in_tempdir(Arc::clone(&backend));
    let mut raw = UnixStream::connect(&socket).await.unwrap();
    raw.write_all(b"{\"id\": 1, \"method\": \"world.list\"}\n")
        .await
        .unwrap();
    take_permit(&backend.entered).await;
    drop(raw);

    backend.gate.add_permits(1);
    take_permit(&backend.finished).await;

    stop.send(()).unwrap();
    tokio::time::timeout(TIMEOUT, task)
        .await
        .expect("serve did not stop")
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn repeated_members_and_wrongly_typed_ids_are_refused_without_echo() {
    let server = Server::start_open().await;
    let (mut reader, mut writer) = server.raw().await;

    writer
        .write_all(
            b"{\"id\": 1, \"method\": \"world.reset\", \
              \"params\": {\"world\": 1, \"confirm\": false, \"confirm\": true}}\n",
        )
        .await
        .unwrap();
    let response = read_json(&mut reader).await;
    assert_eq!(response["id"], Value::Null);
    assert_eq!(
        response["error"]["code"],
        json!(AdminError::INVALID_REQUEST)
    );

    writer
        .write_all(
            b"{\"id\": 2, \"method\": \"account.allow\", \
              \"params\": {\"glyph_account_id\": 12345678}}\n",
        )
        .await
        .unwrap();
    let response = read_json(&mut reader).await;
    assert_eq!(response["id"], json!(2));
    assert_eq!(response["error"]["code"], json!(AdminError::INVALID_PARAMS));
    let message = response["error"]["message"].as_str().unwrap();
    assert!(!message.contains("12345678"), "{message}");

    assert!(server.backend.seen().is_empty());
    server.stop().await;
}

#[tokio::test]
async fn client_refuses_oversized_requests_and_reports_connect_failures() {
    let server = Server::start_open().await;
    let mut client = server.client().await;
    let huge = Request::AuditTail(AuditTailParams {
        n: 1,
        action_prefix: Some("x".repeat(MAX_LINE_BYTES)),
    });
    assert!(matches!(
        client.call(&huge).await,
        Err(ClientError::RequestTooLarge { .. })
    ));
    assert!(
        client.call(&Request::Status).await.is_ok(),
        "nothing was sent"
    );
    server.stop().await;

    let dir = short_tempdir();
    let missing = dir.path().join("absent.sock");
    match AdminClient::connect(&missing).await {
        Err(ClientError::Connect { path, source }) => {
            assert_eq!(path, missing);
            assert_eq!(source.kind(), std::io::ErrorKind::NotFound);
        }
        other => panic!("expected a connect error, got {other:?}"),
    }
}

#[tokio::test]
async fn client_rejects_mismatched_response_ids() {
    let dir = short_tempdir();
    let path = dir.path().join("liar.sock");
    let listener = tokio::net::UnixListener::bind(&path).unwrap();
    let liar = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let (read, mut write) = stream.into_split();
        let mut reader = BufReader::new(read);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        write
            .write_all(b"{\"id\": 999, \"result\": 1}\n")
            .await
            .unwrap();
        // Keep the connection open until the client has read the answer.
        let _ = reader.read_line(&mut line).await;
    });
    let mut client = AdminClient::connect(&path).await.unwrap();
    assert!(matches!(
        client.call(&Request::Status).await,
        Err(ClientError::Protocol(_))
    ));
    drop(client);
    liar.await.unwrap();
}

#[tokio::test]
async fn socket_gets_mode_0660_and_the_requested_group() {
    let dir = short_tempdir();
    let (_, gid) = own_ids(dir.path());
    let path = dir.path().join("admin.sock");
    let _listener = bind_admin_socket(&path, Some(gid)).unwrap();
    let metadata = std::fs::symlink_metadata(&path).unwrap();
    assert!(metadata.file_type().is_socket());
    assert_eq!(metadata.permissions().mode() & 0o7777, SOCKET_MODE);
    assert_eq!(metadata.gid(), gid);
    // The staging directory is gone.
    let leftovers: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(leftovers, ["admin.sock"]);
}

#[tokio::test]
async fn stale_sockets_are_replaced_but_live_sockets_and_other_files_are_not() {
    let dir = short_tempdir();

    let stale = dir.path().join("stale.sock");
    drop(std::os::unix::net::UnixListener::bind(&stale).unwrap());
    assert!(
        std::fs::symlink_metadata(&stale)
            .unwrap()
            .file_type()
            .is_socket()
    );
    let listener = bind_admin_socket(&stale, None).unwrap();
    let (stop, stopped) = oneshot::channel::<()>();
    let server = tokio::spawn(serve(
        listener,
        Arc::new(Fake::default()),
        AccessPolicy::for_current_process(None).unwrap(),
        async {
            let _ = stopped.await;
        },
    ));
    let mut client = AdminClient::connect(&stale).await.unwrap();
    assert!(client.call(&Request::Status).await.is_ok());
    stop.send(()).unwrap();
    server.await.unwrap().unwrap();

    let live = dir.path().join("live.sock");
    let _held = bind_admin_socket(&live, None).unwrap();
    let error = bind_admin_socket(&live, None).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::AddrInUse);

    let regular = dir.path().join("file.sock");
    std::fs::write(&regular, b"keep me").unwrap();
    let error = bind_admin_socket(&regular, None).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read(&regular).unwrap(), b"keep me");

    let link = dir.path().join("link.sock");
    std::os::unix::fs::symlink(&regular, &link).unwrap();
    assert!(bind_admin_socket(&link, None).is_err());
    assert_eq!(std::fs::read(&regular).unwrap(), b"keep me");
}

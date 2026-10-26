//! End-to-end tests: trovectl's `run` against trove-admin's `serve` with a fake backend, over a
//! real Unix socket in a temporary directory.

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use trove_admin::results::{
    AccountLabel, AccountSummary, ApplyReport, AuditEntry, ImportStatus, MessageCount,
    PendingLogin, ProfileResetReport, ProtectedArea, PuppetStatus, SeenMob, ServerStatus,
    TableChanges, WorldResetReport, WorldSummary,
};
use trove_admin::{
    AccessPolicy, AccountId, Actor, AdminBackend, AdminError, AreaId, ImportApplyParams,
    ImportState, MergeMode, MobName, PuppetAction, Request, Timestamp, WorldId, WorldKind,
    WorldRef, bind_admin_socket, serve, to_result,
};
use trovectl::{EXIT_CONNECT, EXIT_ERROR, EXIT_OK, EXIT_USAGE, Io, run};

const TIMEOUT: Duration = Duration::from_secs(10);

/// Backend that records requests, keeps allowed accounts in memory and answers with canned data.
#[derive(Default)]
struct Fake {
    seen: Mutex<Vec<Request>>,
    accounts: Mutex<Vec<AccountSummary>>,
    /// A broken troved answering `import.apply` wrongly.
    apply_fault: Mutex<Option<ApplyFault>>,
}

/// Ways a broken troved could answer `import.apply`.
#[derive(Debug, Clone, Copy)]
enum ApplyFault {
    /// Applies even when asked for a dry run.
    IgnoresDryRun,
    /// Reports on another account.
    OtherAccount,
    /// Answers with something that is not an apply report.
    NotAReport,
}

fn at(seconds: i64) -> Timestamp {
    Timestamp::from_unix_seconds(seconds).unwrap()
}

/// Puppet 1, which exists; any other id does not.
fn puppet_one() -> PuppetStatus {
    PuppetStatus {
        id: 1,
        account: AccountId(3),
        entity: 70_001,
        world: WorldId(1),
        visible: false,
        position: [-10.5, 64.0, 3.0],
        yaw_degrees: 0.0,
        mode: "walking".to_owned(),
        health_percent: Some(100.0),
        hits_dealt: 0,
        damage_dealt: 0,
        kills: 0,
        hits_taken: 0,
        mobs: vec![SeenMob {
            entity: 4_242,
            asset_path: Some("\u{202e}mobs/trex".to_owned()),
            position: [0.0, 64.0, 0.0],
            distance: 10.9,
            health: Some(120),
            dying: false,
        }],
        received: vec![MessageCount {
            name: "EntityUpdate".to_owned(),
            count: 3,
        }],
        note: None,
    }
}

impl AdminBackend for Fake {
    async fn handle(&self, _actor: Actor, request: Request) -> Result<Value, AdminError> {
        self.seen.lock().unwrap().push(request.clone());
        match request {
            Request::Status => to_result(&ServerStatus {
                version: "0.1.0".to_owned(),
                uptime_s: 61,
                build_profile: None,
                roles: vec!["admin".to_owned()],
                sessions: vec![],
            }),
            Request::AccountPending => to_result(&[PendingLogin {
                token: "p-7f3a".to_owned(),
                masked_glyph_id: "***321".to_owned(),
                // Taken from a refused login, so anything at all.
                display_name: Some("\u{202e}evil\u{1b}[2J".to_owned()),
                first_seen: at(1_000_000_000),
                last_seen: at(1_000_000_060),
                attempts: 3,
            }]),
            Request::AccountAllowPending(params) => to_result(&AccountSummary {
                id: AccountId(2),
                label: params.display_name.map(|name| name.to_string()),
                masked_glyph_id: "***321".to_owned(),
                allowed: true,
                import_state: ImportState::Never,
                imported_at: None,
            }),
            Request::ImportApply(params) if self.apply_fault.lock().unwrap().is_some() => {
                let fault = self.apply_fault.lock().unwrap().unwrap();
                match fault {
                    ApplyFault::NotAReport => to_result(&json!({"applied": "maybe"})),
                    ApplyFault::IgnoresDryRun | ApplyFault::OtherAccount => {
                        let other = matches!(fault, ApplyFault::OtherAccount);
                        to_result(&ApplyReport {
                            account: AccountLabel {
                                id: AccountId(
                                    params.account.id().unwrap_or(AccountId(3)).0
                                        + u64::from(other),
                                ),
                                label: None,
                            },
                            dry_run: params.dry_run && other,
                            mode: params.mode,
                            include_cornerstone: params.include_cornerstone,
                            tables: vec![],
                            cornerstone_revision: None,
                        })
                    }
                }
            }
            Request::AccountAllow(params) => {
                let mut accounts = self.accounts.lock().unwrap();
                let summary = AccountSummary {
                    id: AccountId(accounts.len() as u64 + 1),
                    label: params.display_name.map(|name| name.to_string()),
                    masked_glyph_id: params.glyph_account_id.masked(),
                    allowed: true,
                    import_state: ImportState::Never,
                    imported_at: None,
                };
                accounts.push(summary.clone());
                to_result(&summary)
            }
            Request::AccountList => to_result(&*self.accounts.lock().unwrap()),
            Request::AccountDeny(params) => Err(AdminError::not_found(format!(
                "account {} does not exist",
                params.account
            ))),
            Request::ImportApply(params) => to_result(&ApplyReport {
                account: AccountLabel {
                    id: params.account.id().unwrap_or(AccountId(3)),
                    label: Some("Rick".to_owned()),
                },
                dry_run: params.dry_run,
                mode: params.mode,
                include_cornerstone: params.include_cornerstone,
                tables: vec![TableChanges {
                    table: "characters".to_owned(),
                    added: 2,
                    replaced: 1,
                    kept_local: 3,
                    unchanged: 10,
                }],
                cornerstone_revision: params.include_cornerstone.then_some(7),
            }),
            Request::WorldReset(params) => to_result(&WorldResetReport {
                world: WorldSummary {
                    id: WorldId(1),
                    name: params.world.to_string(),
                    kind: WorldKind::Hub,
                    seed: 9,
                    areas: 1,
                    players: 0,
                    pvp: false,
                    protection: true,
                    tier: None,
                },
                chunk_edits_removed: 42,
                objects_removed: 0,
            }),
            Request::ImportSkip(params) => to_result(&ImportStatus {
                account: AccountLabel {
                    id: params.account.id().unwrap_or(AccountId(3)),
                    label: Some("Tester".to_owned()),
                },
                state: ImportState::Imported,
                imported_at: Some(at(1_000_000_000)),
                imported_from_build: None,
                staged_rows: Default::default(),
            }),
            Request::AccountResetProfile(params) => to_result(&ProfileResetReport {
                account: AccountLabel {
                    id: params.account.id().unwrap_or(AccountId(3)),
                    label: Some("Tester".to_owned()),
                },
                snapshot: 12,
                removed: [("characters", 1), ("collections", 3), ("profile_meta", 1)]
                    .into_iter()
                    .map(|(table, rows)| (table.to_owned(), rows))
                    .collect(),
            }),
            Request::WorldProtect(params) => to_result(&ProtectedArea {
                id: AreaId(1),
                world_id: WorldId(1),
                aabb: params.aabb,
                label: params.label,
                created_at: at(1_000_000_000),
            }),
            Request::PuppetAct(params) if params.puppet == 1 => to_result(&puppet_one()),
            Request::PuppetStatus(params) | Request::PuppetRemove(params) if params.puppet == 1 => {
                to_result(&puppet_one())
            }
            Request::PuppetAct(trove_admin::PuppetActParams { puppet, .. })
            | Request::PuppetStatus(trove_admin::PuppetParams { puppet })
            | Request::PuppetRemove(trove_admin::PuppetParams { puppet }) => {
                Err(AdminError::not_found(format!("no puppet {puppet}")))
            }
            Request::PuppetList => to_result(&[puppet_one()]),
            Request::AuditTail(_) => to_result(&[AuditEntry {
                id: 17,
                ts: at(1_000_000_000),
                actor_uid: 1000,
                actor_pid: Some(4242),
                action: "import.apply".to_owned(),
                target: Some("#3".to_owned()),
                before_hash: None,
                after_hash: None,
                note: Some("evil \u{1b}[31m note".to_owned()),
            }]),
            other => Err(AdminError::internal(format!(
                "fake backend does not handle {}",
                other.method()
            ))),
        }
    }
}

struct Harness {
    dir: TempDir,
    socket: PathBuf,
    backend: Arc<Fake>,
    stop: Option<oneshot::Sender<()>>,
    task: JoinHandle<std::io::Result<()>>,
}

struct Output {
    code: u8,
    out: String,
    err: String,
}

impl Harness {
    async fn start() -> Self {
        let dir = short_tempdir();
        let socket = dir.path().join("admin.sock");
        let listener = bind_admin_socket(&socket, None).unwrap();
        let backend = Arc::new(Fake::default());
        let (stop, stopped) = oneshot::channel::<()>();
        let task = tokio::spawn(serve(
            listener,
            Arc::clone(&backend),
            AccessPolicy::for_current_process(None).unwrap(),
            async {
                let _ = stopped.await;
            },
        ));
        Self {
            dir,
            socket,
            backend,
            stop: Some(stop),
            task,
        }
    }

    fn seen(&self) -> Vec<Request> {
        self.backend.seen.lock().unwrap().clone()
    }

    async fn run(&self, args: &[&str]) -> Output {
        self.run_with(args, "", false).await
    }

    async fn run_with(&self, args: &[&str], input: impl AsRef<[u8]>, interactive: bool) -> Output {
        let mut argv = vec![
            "trovectl".to_owned(),
            "--socket".to_owned(),
            self.socket.to_str().unwrap().to_owned(),
        ];
        argv.extend(args.iter().map(|arg| (*arg).to_owned()));
        invoke(argv, input, interactive).await
    }

    async fn stop(mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        tokio::time::timeout(TIMEOUT, &mut self.task)
            .await
            .expect("serve did not stop")
            .unwrap()
            .unwrap();
    }
}

async fn invoke(argv: Vec<String>, input: impl AsRef<[u8]>, interactive: bool) -> Output {
    let mut io = Io {
        out: Vec::new(),
        err: Vec::new(),
        input: Cursor::new(input.as_ref().to_vec()),
        interactive,
    };
    let code = tokio::time::timeout(TIMEOUT, run(argv, &mut io))
        .await
        .expect("trovectl timed out");
    Output {
        code,
        out: String::from_utf8(io.out).unwrap(),
        err: String::from_utf8(io.err).unwrap(),
    }
}

/// Unix socket paths are limited to 108 bytes, so keep test directories short.
fn short_tempdir() -> TempDir {
    let base = std::env::temp_dir();
    let base = if base.as_os_str().len() <= 60 {
        base
    } else {
        PathBuf::from("/tmp")
    };
    tempfile::Builder::new()
        .prefix("tctl")
        .tempdir_in(base)
        .unwrap()
}

fn apply_request(dry_run: bool, mode: MergeMode, include_cornerstone: bool) -> Request {
    Request::ImportApply(ImportApplyParams {
        account: "3".parse().unwrap(),
        mode,
        include_cornerstone,
        dry_run,
    })
}

/// Parses a stream of concatenated JSON documents.
fn json_documents(text: &str) -> Vec<Value> {
    serde_json::Deserializer::from_str(text)
        .into_iter::<Value>()
        .map(Result::unwrap)
        .collect()
}

#[tokio::test]
async fn allow_then_list_masks_the_glyph_id() {
    let h = Harness::start().await;

    let allowed = h
        .run(&["account", "allow", "12345678", "--name", "Rick"])
        .await;
    assert_eq!(allowed.code, EXIT_OK, "{}", allowed.err);
    assert_eq!(
        allowed.out,
        "allowed #1 (Rick): Glyph id ***678, import never\n"
    );
    let seen = h.seen();
    let Request::AccountAllow(params) = &seen[0] else {
        panic!("unexpected request {seen:?}");
    };
    assert_eq!(params.glyph_account_id.expose(), "12345678");
    assert_eq!(params.display_name.as_ref().unwrap().as_str(), "Rick");

    let listed = h.run(&["account", "list"]).await;
    assert_eq!(listed.code, EXIT_OK, "{}", listed.err);
    let lines: Vec<&str> = listed.out.lines().collect();
    assert_eq!(lines.len(), 2, "{}", listed.out);
    assert_eq!(
        lines[0].split_whitespace().collect::<Vec<_>>(),
        [
            "ID", "LABEL", "GLYPH", "ID", "ALLOWED", "IMPORT", "IMPORTED", "AT"
        ]
    );
    assert_eq!(
        lines[1].split_whitespace().collect::<Vec<_>>(),
        ["#1", "Rick", "***678", "yes", "never", "-"]
    );
    assert!(!listed.out.contains("12345678"));

    // --json works before or after the verb and prints the raw result.
    for args in [["--json", "account", "list"], ["account", "list", "--json"]] {
        let json = h.run(&args).await;
        assert_eq!(json.code, EXIT_OK, "{}", json.err);
        let value: Value = serde_json::from_str(&json.out).unwrap();
        assert_eq!(value[0]["id"], json!(1));
        assert_eq!(value[0]["masked_glyph_id"], json!("***678"));
    }
    h.stop().await;
}

#[tokio::test]
async fn import_apply_refuses_without_a_terminal_or_yes() {
    let h = Harness::start().await;
    let result = h.run(&["import", "apply", "3"]).await;
    assert_eq!(result.code, EXIT_USAGE);
    assert!(
        result
            .out
            .starts_with("Dry run of import apply for account #3 (Rick)"),
        "{}",
        result.out
    );
    assert!(result.err.contains("--yes"), "{}", result.err);
    assert_eq!(h.seen(), [apply_request(true, MergeMode::Merge, false)]);
    h.stop().await;
}

#[tokio::test]
async fn import_apply_asks_on_a_terminal_and_applies_on_yes() {
    let h = Harness::start().await;
    let result = h
        .run_with(
            &[
                "import",
                "apply",
                "#3",
                "--mode",
                "remote-wins",
                "--include",
                "cornerstone",
            ],
            "y\n",
            true,
        )
        .await;
    assert_eq!(result.code, EXIT_OK, "{}", result.err);
    assert_eq!(
        result.err,
        "Apply these changes to account #3 (Rick)? [y/N] "
    );
    assert_eq!(
        h.seen(),
        [
            apply_request(true, MergeMode::RemoteWins, true),
            apply_request(false, MergeMode::RemoteWins, true),
        ]
    );
    let dry_run_at = result.out.find("Dry run of import apply").unwrap();
    let applied_at = result
        .out
        .find("Applied import for account #3 (Rick)")
        .unwrap();
    assert!(dry_run_at < applied_at, "{}", result.out);
    assert!(result.out.contains("cornerstone: would write revision 7"));
    assert!(result.out.contains("cornerstone: wrote revision 7"));
    h.stop().await;
}

#[tokio::test]
async fn import_apply_declined_or_unanswered_applies_nothing() {
    for answer in ["n\n", "\n", "", "yes please\n"] {
        let h = Harness::start().await;
        let result = h.run_with(&["import", "apply", "3"], answer, true).await;
        assert_eq!(result.code, EXIT_ERROR, "answer {answer:?}");
        assert!(result.err.contains("nothing was applied"), "{}", result.err);
        assert_eq!(h.seen(), [apply_request(true, MergeMode::Merge, false)]);
        h.stop().await;
    }
}

#[tokio::test]
async fn import_apply_with_yes_skips_the_prompt() {
    let h = Harness::start().await;
    let result = h.run(&["import", "apply", "3", "--yes"]).await;
    assert_eq!(result.code, EXIT_OK, "{}", result.err);
    assert!(result.err.is_empty(), "{}", result.err);
    assert_eq!(
        h.seen(),
        [
            apply_request(true, MergeMode::Merge, false),
            apply_request(false, MergeMode::Merge, false),
        ]
    );

    // With --json, both results are printed, dry run first.
    let json = h.run(&["--json", "import", "apply", "3", "-y"]).await;
    assert_eq!(json.code, EXIT_OK, "{}", json.err);
    let documents = json_documents(&json.out);
    assert_eq!(documents.len(), 2);
    assert_eq!(documents[0]["dry_run"], json!(true));
    assert_eq!(documents[1]["dry_run"], json!(false));
    h.stop().await;
}

#[tokio::test]
async fn import_apply_by_display_name_applies_the_account_the_dry_run_named() {
    let h = Harness::start().await;
    let result = h.run(&["import", "apply", "Rick", "--yes"]).await;
    assert_eq!(result.code, EXIT_OK, "{}", result.err);
    let by_name = Request::ImportApply(ImportApplyParams {
        account: "Rick".parse().unwrap(),
        mode: MergeMode::Merge,
        include_cornerstone: false,
        dry_run: true,
    });
    // The dry run names the account by its name; the apply by the id it answered for.
    assert_eq!(
        h.seen(),
        [by_name, apply_request(false, MergeMode::Merge, false)]
    );
    h.stop().await;
}

#[tokio::test]
async fn import_apply_dry_run_sends_only_the_dry_run() {
    let h = Harness::start().await;
    let result = h.run(&["import", "apply", "3", "--dry-run"]).await;
    assert_eq!(result.code, EXIT_OK, "{}", result.err);
    assert!(result.err.is_empty());
    assert!(result.out.contains("TABLE"), "{}", result.out);
    assert!(
        result.out.contains("cornerstone: unchanged"),
        "{}",
        result.out
    );
    assert_eq!(h.seen(), [apply_request(true, MergeMode::Merge, false)]);
    h.stop().await;
}

#[tokio::test]
async fn world_reset_needs_yes() {
    let h = Harness::start().await;
    let refused = h.run(&["world", "reset", "hub"]).await;
    assert_eq!(refused.code, EXIT_USAGE);
    assert!(refused.err.contains("--yes"), "{}", refused.err);
    assert!(h.seen().is_empty(), "nothing may be sent without --yes");

    let reset = h.run(&["world", "reset", "hub", "--yes"]).await;
    assert_eq!(reset.code, EXIT_OK, "{}", reset.err);
    assert_eq!(
        reset.out,
        "reset world #1 hub: 42 block edits and 0 placed objects discarded\n"
    );
    let Request::WorldReset(params) = &h.seen()[0] else {
        panic!("expected world.reset");
    };
    assert_eq!(params.world, "hub".parse::<WorldRef>().unwrap());
    assert!(params.confirm);
    h.stop().await;
}

#[tokio::test]
async fn import_skip_needs_yes() {
    let h = Harness::start().await;
    let refused = h.run(&["import", "skip", "5"]).await;
    assert_eq!(refused.code, EXIT_USAGE);
    assert!(refused.err.contains("--yes"), "{}", refused.err);
    assert!(refused.err.contains("import arm"), "{}", refused.err);
    assert!(h.seen().is_empty(), "nothing may be sent without --yes");

    let skipped = h.run(&["import", "skip", "#5", "-y"]).await;
    assert_eq!(skipped.code, EXIT_OK, "{}", skipped.err);
    assert_eq!(
        skipped.out,
        "account #5 (Tester): import imported\nlast imported 2001-09-09T01:46:40Z from build -\nstaged rows: none\n"
    );
    let Request::ImportSkip(params) = &h.seen()[0] else {
        panic!("expected import.skip");
    };
    assert_eq!(params.account.id(), Some(AccountId(5)));
    assert!(params.confirm);
    h.stop().await;
}

#[tokio::test]
async fn account_reset_profile_needs_yes() {
    let h = Harness::start().await;
    let refused = h.run(&["account", "reset-profile", "5"]).await;
    assert_eq!(refused.code, EXIT_USAGE);
    assert!(refused.err.contains("--yes"), "{}", refused.err);
    assert!(refused.err.contains("snapshot"), "{}", refused.err);
    assert!(h.seen().is_empty(), "nothing may be sent without --yes");

    let reset = h.run(&["account", "reset-profile", "#5", "--yes"]).await;
    assert_eq!(reset.code, EXIT_OK, "{}", reset.err);
    assert_eq!(
        reset.out,
        "reset the profile of account #5 (Tester): removed characters 1, collections 3, \
         profile_meta 1; snapshot 12 keeps the old one\n"
    );
    let Request::AccountResetProfile(params) = &h.seen()[0] else {
        panic!("expected account.reset_profile");
    };
    assert_eq!(params.account.id(), Some(AccountId(5)));
    assert!(params.confirm);
    h.stop().await;
}

#[tokio::test]
async fn protect_accepts_negative_coordinates_and_audit_output_is_escaped() {
    let h = Harness::start().await;
    let result = h
        .run(&[
            "world", "protect", "hub", "--min", "-8,0,-8", "--max", "8,64,8", "--label", "centre",
        ])
        .await;
    assert_eq!(result.code, EXIT_OK, "{}", result.err);
    assert_eq!(
        result.out,
        "protected area #1 in world #1: -8,0,-8..8,64,8 (centre)\n"
    );

    let audit = h
        .run(&["audit", "tail", "-n", "5", "--action", "import."])
        .await;
    assert_eq!(audit.code, EXIT_OK, "{}", audit.err);
    assert!(audit.out.starts_with("ID"), "{}", audit.out);
    assert!(audit.out.contains("2001-09-09T01:46:40Z"), "{}", audit.out);
    assert!(
        !audit.out.contains('\u{1b}'),
        "control characters must be escaped"
    );
    assert!(audit.out.contains("\\u{1b}"), "{}", audit.out);
    let Request::AuditTail(params) = &h.seen()[1] else {
        panic!("expected audit.tail");
    };
    assert_eq!(params.n, 5);
    assert_eq!(params.action_prefix.as_deref(), Some("import."));
    h.stop().await;
}

#[tokio::test]
async fn exit_codes() {
    let h = Harness::start().await;

    let rpc_error = h.run(&["account", "deny", "99"]).await;
    assert_eq!(rpc_error.code, EXIT_ERROR);
    assert!(
        rpc_error
            .err
            .contains("account.deny: not found: account #99 does not exist"),
        "{}",
        rpc_error.err
    );

    for usage in [
        &["world", "frobnicate"][..],
        &["account", "allow"],
        &["account", "allow", "someone@example.com"],
        &["audit", "tail", "-n", "0"],
        &["world", "create", "9lives", "--kind", "hub"],
        &[
            "world", "protect", "hub", "--min", "1,0,0", "--max", "0,0,0",
        ],
        &[
            "world", "protect", "hub", "--min", "0,0,0", "--max", "1,1,1", "--label", "",
        ],
        &[],
    ] {
        let result = h.run(usage).await;
        assert_eq!(result.code, EXIT_USAGE, "{usage:?}: {}", result.err);
        assert!(!result.err.is_empty());
        assert!(
            !result.err.contains("someone@example.com"),
            "{}",
            result.err
        );
    }
    assert_eq!(h.seen().len(), 1, "usage errors send nothing");

    let help = h.run(&["--help"]).await;
    assert_eq!(help.code, EXIT_OK);
    assert!(help.out.contains("Usage:"), "{}", help.out);
    assert!(help.out.contains("Exit codes"), "{}", help.out);

    let missing = h.dir.path().join("missing.sock");
    let offline = invoke(
        vec![
            "trovectl".to_owned(),
            "--socket".to_owned(),
            missing.to_str().unwrap().to_owned(),
            "status".to_owned(),
        ],
        "",
        false,
    )
    .await;
    assert_eq!(offline.code, EXIT_CONNECT);
    assert!(offline.err.contains("is troved running"), "{}", offline.err);

    h.stop().await;
}

#[tokio::test]
async fn import_apply_stops_unless_the_preview_is_a_dry_run_of_the_request() {
    for (fault, expected) in [
        (
            ApplyFault::IgnoresDryRun,
            "did not treat the preview as a dry run",
        ),
        (
            ApplyFault::OtherAccount,
            "different account, mode or cornerstone",
        ),
        (ApplyFault::NotAReport, "did not return an apply report"),
    ] {
        for (args, input, interactive) in [
            (&["import", "apply", "3", "--yes"][..], "", false),
            (&["import", "apply", "3"][..], "y\n", true),
            (&["--json", "import", "apply", "3", "-y"][..], "", false),
        ] {
            let h = Harness::start().await;
            *h.backend.apply_fault.lock().unwrap() = Some(fault);
            let result = h.run_with(args, input, interactive).await;
            assert_eq!(
                result.code, EXIT_ERROR,
                "{fault:?} {args:?}: {}",
                result.err
            );
            assert!(result.err.contains(expected), "{fault:?}: {}", result.err);
            assert!(
                !result.err.contains("[y/N]"),
                "{fault:?}: prompted anyway: {}",
                result.err
            );
            assert_eq!(
                h.seen(),
                [apply_request(true, MergeMode::Merge, false)],
                "{fault:?} {args:?}: only the dry run may be sent"
            );
            h.stop().await;
        }
    }
}

#[tokio::test]
async fn unreadable_answers_apply_nothing() {
    let h = Harness::start().await;
    let result = h
        .run_with(&["import", "apply", "3"], [0xff, 0xfe, b'\n'], true)
        .await;
    assert_eq!(result.code, EXIT_ERROR, "{}", result.err);
    assert!(
        result.err.contains("cannot read the answer"),
        "{}",
        result.err
    );
    assert_eq!(h.seen(), [apply_request(true, MergeMode::Merge, false)]);
    h.stop().await;
}

#[tokio::test]
async fn pending_logins_are_escaped_and_allow_pending_sends_the_token() {
    let h = Harness::start().await;
    let pending = h.run(&["account", "pending"]).await;
    assert_eq!(pending.code, EXIT_OK, "{}", pending.err);
    assert!(pending.out.contains("p-7f3a"), "{}", pending.out);
    assert!(pending.out.contains("***321"), "{}", pending.out);
    for raw in ['\u{202e}', '\u{1b}'] {
        assert!(!pending.out.contains(raw), "{raw:?} reached the terminal");
    }
    assert!(
        pending.out.contains("\\u{202e}evil\\u{1b}[2J"),
        "{}",
        pending.out
    );

    // --json escapes them as well, and still decodes to the same text.
    let json = h.run(&["account", "pending", "--json"]).await;
    assert_eq!(json.code, EXIT_OK, "{}", json.err);
    for raw in ['\u{202e}', '\u{1b}'] {
        assert!(!json.out.contains(raw), "{raw:?} reached the terminal");
    }
    let value: Value = serde_json::from_str(&json.out).unwrap();
    assert_eq!(value[0]["display_name"], json!("\u{202e}evil\u{1b}[2J"));

    let allowed = h
        .run(&["account", "allow-pending", "p-7f3a", "--name", "Friend"])
        .await;
    assert_eq!(allowed.code, EXIT_OK, "{}", allowed.err);
    assert_eq!(
        allowed.out,
        "allowed #2 (Friend): Glyph id ***321, import never\n"
    );
    let Some(Request::AccountAllowPending(params)) = h.seen().pop() else {
        panic!("expected account.allow_pending");
    };
    assert_eq!(params.token.as_str(), "p-7f3a");
    assert_eq!(params.display_name.as_ref().unwrap().as_str(), "Friend");
    h.stop().await;
}

#[tokio::test]
async fn puppet_act_sends_the_action_and_shows_the_puppet() {
    let h = Harness::start().await;
    let acted = h
        .run(&["puppet", "act", "1", "goto", "-10.5", "64", "3"])
        .await;
    assert_eq!(acted.code, EXIT_OK, "{}", acted.err);
    assert!(
        acted.out.starts_with(
            "puppet 1: account #3, entity 70001, world #1, hidden\n\
             mode walking, position -10.5, 64.0, 3.0, yaw 0.0, health 100.0%\n"
        ),
        "{}",
        acted.out
    );
    assert!(acted.out.contains("\\u{202e}mobs/trex"), "{}", acted.out);
    assert!(!acted.out.contains('\u{202e}'), "{}", acted.out);
    assert!(acted.out.contains("EntityUpdate"), "{}", acted.out);

    let spawned = h.run(&["puppet", "act", "1", "spawn", "trex"]).await;
    assert_eq!(spawned.code, EXIT_OK, "{}", spawned.err);
    let seen = h.seen();
    let [Request::PuppetAct(goto), Request::PuppetAct(spawn)] = seen.as_slice() else {
        panic!("unexpected requests {seen:?}");
    };
    assert_eq!(goto.puppet, 1);
    assert_eq!(
        goto.action,
        PuppetAction::Goto {
            x: -10.5,
            y: 64.0,
            z: 3.0
        }
    );
    assert_eq!(
        spawn.action,
        PuppetAction::Spawn {
            mob: MobName::new("trex").unwrap(),
            count: 1
        }
    );

    // Values out of range never leave trovectl.
    for usage in [
        &["puppet", "act", "1", "teleport", "0", "2e6", "0"][..],
        &["puppet", "act", "1", "attack", "90"],
        &["puppet", "act", "1", "face", "nan"],
        &["puppet", "act", "1", "spawn", "trex", "9"],
        &["puppet", "act", "1", "spawn", "Trex"],
    ] {
        let result = h.run(usage).await;
        assert_eq!(result.code, EXIT_USAGE, "{usage:?}: {}", result.err);
    }
    assert_eq!(h.seen().len(), 2, "usage errors send nothing");

    let missing = h.run(&["puppet", "status", "9"]).await;
    assert_eq!(missing.code, EXIT_ERROR);
    assert!(
        missing
            .err
            .contains("puppet.status: not found: no puppet 9"),
        "{}",
        missing.err
    );

    let removed = h.run(&["puppet", "remove", "1"]).await;
    assert_eq!(removed.code, EXIT_OK, "{}", removed.err);
    assert!(
        removed
            .out
            .starts_with("removed puppet 1, as it was last:\npuppet 1: "),
        "{}",
        removed.out
    );

    let listed = h.run(&["puppet", "list"]).await;
    assert_eq!(listed.code, EXIT_OK, "{}", listed.err);
    assert_eq!(listed.out.lines().count(), 2, "{}", listed.out);
    let json = h.run(&["puppet", "list", "--json"]).await;
    assert_eq!(json.code, EXIT_OK, "{}", json.err);
    let value: Value = serde_json::from_str(&json.out).unwrap();
    assert_eq!(value[0]["mode"], json!("walking"));
    assert_eq!(value[0]["position"], json!([-10.5, 64.0, 3.0]));
    h.stop().await;
}

/// The real binary: socket from TROVED_ADMIN_SOCK, stdin not a terminal, process exit codes.
#[tokio::test]
async fn binary_uses_the_environment_socket_and_its_exit_codes() {
    let h = Harness::start().await;
    let missing = h.dir.path().join("missing.sock");
    let trovectl = |socket: &std::path::Path, args: &[&str]| {
        tokio::process::Command::new(env!("CARGO_BIN_EXE_trovectl"))
            .args(args)
            .env("TROVED_ADMIN_SOCK", socket)
            .output()
    };

    let status = trovectl(&h.socket, &["status"]).await.unwrap();
    assert_eq!(status.status.code(), Some(i32::from(EXIT_OK)));
    let out = String::from_utf8(status.stdout).unwrap();
    assert!(out.starts_with("troved 0.1.0, up 1m 1s"), "{out}");

    // stdin is not a terminal: the dry run is shown, nothing is applied.
    let apply = trovectl(&h.socket, &["import", "apply", "3"])
        .await
        .unwrap();
    assert_eq!(apply.status.code(), Some(i32::from(EXIT_USAGE)));
    assert!(String::from_utf8(apply.stdout).unwrap().contains("Dry run"));
    assert!(String::from_utf8(apply.stderr).unwrap().contains("--yes"));

    let offline = trovectl(&missing, &["status"]).await.unwrap();
    assert_eq!(offline.status.code(), Some(i32::from(EXIT_CONNECT)));
    // --socket wins over the environment.
    let socket = h.socket.to_str().unwrap();
    let flag = trovectl(&missing, &["--socket", socket, "status"])
        .await
        .unwrap();
    assert_eq!(flag.status.code(), Some(i32::from(EXIT_OK)));

    assert_eq!(
        h.seen(),
        [
            Request::Status,
            apply_request(true, MergeMode::Merge, false),
            Request::Status,
        ]
    );
    h.stop().await;
}

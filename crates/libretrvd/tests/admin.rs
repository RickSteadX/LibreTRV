//! Every admin method end to end over the socket with `libretrv_admin::AdminClient`, against the
//! real backend and store, including the audit rows each mutation writes.

mod support;

use libretrv_admin::results::{
    AccountSummary, ApplyReport, AuditEntry, ImportStatus, PendingLogin, ProtectedArea,
    ServerStatus, WorldProtectionReport, WorldPvpReport, WorldResetReport, WorldSummary,
};
use libretrv_admin::{
    Aabb, AccountAllowParams, AccountId, AccountParams, AccountRef, AdminClient, AdminError,
    AuditTailParams, DisplayName, GlyphAccountId, ImportApplyParams, ImportSkipParams, ImportState,
    MergeMode, Request, WorldCreateParams, WorldKind, WorldName, WorldParams, WorldProtectParams,
    WorldProtectionParams, WorldPvpParams, WorldRef, WorldResetParams, WorldUnprotectParams,
};
use libretrv_store::{Actor, Character, ImportKind, ProfileMeta, StagedRow, Store};

use support::*;

/// Glyph ids of the accounts the store is prepared with.
const STAGED: &str = "800000000000301";
const OTHER: &str = "800000000000302";
const ARMED: &str = "800000000000305";

/// An account with a staged re-import, as the relay would leave it, plus an account in `never` and
/// one armed for the relay.
fn prepare(store: &mut Store) {
    let admin = Actor::Admin { uid: 0, pid: 1 };
    let account = store
        .accounts()
        .allow(admin, STAGED, Some("Staged"))
        .unwrap()
        .id;
    store.import().skip(admin, account).unwrap();
    store
        .profile()
        .upsert_character_local(
            account,
            &Character {
                class_id: 1,
                level: 40,
                xp: 1,
                prestige: 0,
                gear: None,
            },
        )
        .unwrap();
    store.import().arm(admin, account).unwrap();
    store
        .import()
        .stage(
            Actor::Server { pid: 1 },
            account,
            ImportKind::Reimport,
            Some("STABLE-103-455-A-339046"),
            &[
                StagedRow::Character(Character {
                    class_id: 1,
                    level: 10,
                    xp: 5,
                    prestige: 0,
                    gear: None,
                }),
                StagedRow::Character(Character {
                    class_id: 2,
                    level: 20,
                    xp: 9,
                    prestige: 1,
                    gear: None,
                }),
                StagedRow::ProfileMeta(ProfileMeta {
                    active_class_id: Some(2),
                    extra: None,
                }),
            ],
        )
        .unwrap();
    store.accounts().allow(admin, OTHER, Some("Other")).unwrap();
    let armed = (store.accounts().allow(admin, ARMED, Some("Armed"))).unwrap();
    store.import().skip(admin, armed.id).unwrap();
    store.import().arm(admin, armed.id).unwrap();
}

async fn audit(admin: &mut AdminClient, n: u32, prefix: Option<&str>) -> Vec<AuditEntry> {
    admin
        .call_as(&Request::AuditTail(AuditTailParams {
            n,
            action_prefix: prefix.map(str::to_owned),
        }))
        .await
        .unwrap()
}

async fn last_audit(admin: &mut AdminClient) -> AuditEntry {
    audit(admin, 1, None).await.pop().unwrap()
}

fn account(id: u64) -> AccountParams {
    AccountParams {
        account: AccountRef::Id(AccountId(id)),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_method_writes_audit() {
    let mut harness = Harness::start_with(Options {
        prepare: Some(Box::new(prepare)),
        ..Options::default()
    })
    .await;
    let mut admin = harness.admin().await;
    let own_uid = libretrv_admin::access::current_euid().unwrap();
    let own_pid = i32::try_from(std::process::id()).unwrap();

    let status: ServerStatus = admin.call_as(&Request::Status).await.unwrap();
    assert_eq!(status.version, env!("CARGO_PKG_VERSION"));
    assert_eq!(status.build_profile.as_deref(), Some("TEST-BUILD"));
    assert_eq!(status.roles, ["as", "world", "admin"]);
    assert!(status.sessions.is_empty());

    // The hub was created on first start, by the server.
    let hub_rows = audit(&mut admin, 50, Some("world.create")).await;
    assert_eq!(hub_rows.len(), 1);
    assert_eq!(
        hub_rows[0].actor_uid, own_uid,
        "server rows carry trvd's uid"
    );

    // account.list masks Glyph ids.
    let accounts: Vec<AccountSummary> = admin.call_as(&Request::AccountList).await.unwrap();
    assert_eq!(accounts.len(), 3);
    assert_eq!(accounts[0].masked_glyph_id, "***301");
    assert_eq!(accounts[0].import_state, ImportState::Staged);
    assert_eq!(accounts[1].import_state, ImportState::Never);
    let staged_id = accounts[0].id;
    let other_id = accounts[1].id;
    let armed_id = accounts[2].id;

    // account.allow
    let allowed: AccountSummary = admin
        .call_as(&Request::AccountAllow(AccountAllowParams {
            glyph_account_id: GlyphAccountId::new("800000000000303").unwrap(),
            display_name: Some(DisplayName::new("Third").unwrap()),
        }))
        .await
        .unwrap();
    assert_eq!(allowed.import_state, ImportState::Never);
    let row = last_audit(&mut admin).await;
    assert_eq!(row.action, "account.allow");
    assert_eq!(row.actor_uid, own_uid);
    assert_eq!(row.actor_pid, Some(own_pid));
    assert_eq!(row.target, Some(format!("account:{}", allowed.id.0)));
    assert!(!row.note.unwrap_or_default().contains("800000000000303"));

    // account.pending and account.allow_pending (a refused login fills the list).
    assert!(
        as_login(&harness, 800_000_000_000_304, "p@example.invalid")
            .await
            .is_err()
    );
    let pending: Vec<PendingLogin> = admin.call_as(&Request::AccountPending).await.unwrap();
    assert_eq!(pending.len(), 1);
    let from_pending: AccountSummary = admin
        .call_as(&Request::AccountAllowPending(
            libretrv_admin::AllowPendingParams {
                token: libretrv_admin::PendingToken::new(pending[0].token.clone()).unwrap(),
                display_name: None,
            },
        ))
        .await
        .unwrap();
    assert_eq!(from_pending.masked_glyph_id, "***304");
    assert_eq!(last_audit(&mut admin).await.action, "account.allow");
    let unknown_token = admin
        .call(&Request::AccountAllowPending(
            libretrv_admin::AllowPendingParams {
                token: libretrv_admin::PendingToken::new("p-00000000").unwrap(),
                display_name: None,
            },
        ))
        .await
        .unwrap_err();
    assert_eq!(unknown_token.rpc().unwrap().code, AdminError::NOT_FOUND);

    // import.status with staged rows; dry run and real apply under the merge policy.
    let status: ImportStatus = admin
        .call_as(&Request::ImportStatus(account(staged_id.0)))
        .await
        .unwrap();
    assert_eq!(status.state, ImportState::Staged);
    assert_eq!(status.staged_rows.get("characters"), Some(&2));
    assert_eq!(status.staged_rows.get("profile_meta"), Some(&1));
    let apply = |dry_run| {
        Request::ImportApply(ImportApplyParams {
            account: AccountRef::Id(staged_id),
            mode: MergeMode::Merge,
            include_cornerstone: false,
            dry_run,
        })
    };
    let preview: ApplyReport = admin.call_as(&apply(true)).await.unwrap();
    assert!(preview.dry_run);
    let characters = preview
        .tables
        .iter()
        .find(|table| table.table == "characters")
        .unwrap();
    assert_eq!((characters.added, characters.kept_local), (1, 1));
    assert_eq!(last_audit(&mut admin).await.action, "import.apply.dry_run");
    let applied: ApplyReport = admin.call_as(&apply(false)).await.unwrap();
    assert!(!applied.dry_run);
    let row = last_audit(&mut admin).await;
    assert_eq!(row.action, "import.apply");
    assert!(row.before_hash.is_some() && row.after_hash.is_some());
    let status: ImportStatus = admin
        .call_as(&Request::ImportStatus(account(staged_id.0)))
        .await
        .unwrap();
    assert_eq!(status.state, ImportState::Imported);
    assert_eq!(
        status.imported_from_build.as_deref(),
        Some("STABLE-103-455-A-339046")
    );
    assert!(status.staged_rows.is_empty());

    // import.arm is refused: with no relay it would lock the account out.
    let error = admin
        .call(&Request::ImportArm(account(staged_id.0)))
        .await
        .unwrap_err();
    assert_eq!(error.rpc().unwrap().code, AdminError::INVALID_STATE);
    let cancelled: ImportStatus = admin
        .call_as(&Request::ImportCancel(account(armed_id.0)))
        .await
        .unwrap();
    assert_eq!(cancelled.state, ImportState::Imported);
    assert_eq!(last_audit(&mut admin).await.action, "import.cancel");

    // import.skip on the never-imported account.
    let skipped: ImportStatus = admin
        .call_as(&Request::ImportSkip(ImportSkipParams {
            account: AccountRef::Id(other_id),
            confirm: true,
        }))
        .await
        .unwrap();
    assert_eq!(skipped.state, ImportState::Imported);
    let row = last_audit(&mut admin).await;
    assert_eq!(row.action, "import.skip");
    assert_eq!(row.actor_uid, own_uid);
    assert_eq!(row.target, Some(format!("account:{}", other_id.0)));

    // A denied account gets no import step; account.deny is audited.
    let denied: AccountSummary = admin
        .call_as(&Request::AccountDeny(account(allowed.id.0)))
        .await
        .unwrap();
    assert!(!denied.allowed);
    assert_eq!(last_audit(&mut admin).await.action, "account.deny");
    let audit_before = audit(&mut admin, 1000, None).await.len();
    let error = admin
        .call(&Request::ImportSkip(ImportSkipParams {
            account: AccountRef::Id(allowed.id),
            confirm: true,
        }))
        .await
        .unwrap_err();
    let rpc = error.rpc().unwrap();
    assert_eq!(rpc.code, AdminError::INVALID_STATE, "{rpc}");
    assert!(rpc.message.contains("denied"), "{rpc}");
    assert_eq!(audit(&mut admin, 1000, None).await.len(), audit_before);

    // Errors for unknown accounts and wrong states.
    let missing = admin
        .call(&Request::ImportStatus(account(9999)))
        .await
        .unwrap_err();
    assert_eq!(missing.rpc().unwrap().code, AdminError::NOT_FOUND);
    let wrong_state = admin
        .call(&Request::ImportCancel(account(other_id.0)))
        .await
        .unwrap_err();
    assert_eq!(wrong_state.rpc().unwrap().code, AdminError::INVALID_STATE);

    // Worlds: list, create (a new instance starts listening), protect, areas, unprotect, reset.
    let worlds: Vec<WorldSummary> = admin.call_as(&Request::WorldList).await.unwrap();
    assert_eq!(worlds.len(), 1);
    assert_eq!(worlds[0].kind, WorldKind::Hub);
    let created: WorldSummary = admin
        .call_as(&Request::WorldCreate(WorldCreateParams {
            name: Some(WorldName::new("adventure-1").unwrap()),
            kind: WorldKind::Adventure,
            seed: Some(u64::MAX - 1),
            tier: None,
        }))
        .await
        .unwrap();
    assert_eq!(created.seed, u64::MAX - 1, "all 64 seed bits survive");
    assert_eq!(last_audit(&mut admin).await.action, "world.create");
    let endpoints = harness.server().worlds();
    assert_eq!(endpoints.len(), 2);
    let new_port = endpoints[1].port;
    assert!(
        tokio::net::TcpStream::connect(("127.0.0.1", new_port))
            .await
            .is_ok()
    );
    let duplicate = admin
        .call(&Request::WorldCreate(WorldCreateParams {
            name: Some(WorldName::new("adventure-1").unwrap()),
            kind: WorldKind::Adventure,
            seed: None,
            tier: None,
        }))
        .await
        .unwrap_err();
    assert_eq!(duplicate.rpc().unwrap().code, AdminError::INVALID_STATE);

    // The hub came with its protected centre, defined once by the server.
    let hub = WorldRef::Name(WorldName::new("hub").unwrap());
    let centre: Vec<ProtectedArea> = admin
        .call_as(&Request::WorldAreas(WorldParams { world: hub.clone() }))
        .await
        .unwrap();
    assert_eq!(centre.len(), 1);
    assert_eq!(
        centre[0].label.as_deref(),
        Some(libretrv_world::provisional::HUB_CENTRE_LABEL)
    );
    let area: ProtectedArea = admin
        .call_as(&Request::WorldProtect(WorldProtectParams {
            world: hub.clone(),
            aabb: Aabb::new([-8, 0, -8], [8, 64, 8]).unwrap(),
            label: Some("centre".to_owned()),
        }))
        .await
        .unwrap();
    assert_eq!(area.label.as_deref(), Some("centre"));
    assert_eq!(last_audit(&mut admin).await.action, "world.protect");
    let areas: Vec<ProtectedArea> = admin
        .call_as(&Request::WorldAreas(WorldParams { world: hub.clone() }))
        .await
        .unwrap();
    assert_eq!(areas, vec![centre[0].clone(), area.clone()]);
    let worlds: Vec<WorldSummary> = admin.call_as(&Request::WorldList).await.unwrap();
    assert_eq!(worlds[0].areas, 2);
    let wrong_world = admin
        .call(&Request::WorldUnprotect(WorldUnprotectParams {
            world: WorldRef::Name(WorldName::new("adventure-1").unwrap()),
            area_id: area.id,
        }))
        .await
        .unwrap_err();
    assert_eq!(wrong_world.rpc().unwrap().code, AdminError::NOT_FOUND);
    let removed: ProtectedArea = admin
        .call_as(&Request::WorldUnprotect(WorldUnprotectParams {
            world: hub.clone(),
            area_id: area.id,
        }))
        .await
        .unwrap();
    assert_eq!(removed.id, area.id);
    assert_eq!(last_audit(&mut admin).await.action, "world.unprotect");
    let reset: WorldResetReport = admin
        .call_as(&Request::WorldReset(WorldResetParams {
            world: hub.clone(),
            confirm: true,
        }))
        .await
        .unwrap();
    assert_eq!((reset.chunk_edits_removed, reset.objects_removed), (0, 0));
    assert_eq!(reset.world.name, "hub");
    assert_eq!(last_audit(&mut admin).await.action, "world.reset");
    // PvP on: stored, shown by world.list, audited; the same switch again changes nothing.
    let pvp: WorldPvpReport = admin
        .call_as(&Request::WorldPvp(WorldPvpParams {
            world: hub.clone(),
            enabled: true,
        }))
        .await
        .unwrap();
    assert!(pvp.changed && pvp.world.pvp);
    let row = last_audit(&mut admin).await;
    assert_eq!(
        (row.action.as_str(), row.note.as_deref()),
        ("world.pvp", Some("pvp on"))
    );
    let worlds: Vec<WorldSummary> = admin.call_as(&Request::WorldList).await.unwrap();
    assert!(worlds.iter().any(|world| world.name == "hub" && world.pvp));
    let again: WorldPvpReport = admin
        .call_as(&Request::WorldPvp(WorldPvpParams {
            world: hub.clone(),
            enabled: true,
        }))
        .await
        .unwrap();
    assert!(!again.changed);
    assert_eq!(
        last_audit(&mut admin).await.action,
        "world.pvp",
        "no new row"
    );
    // Protection off: stored, shown by world.list, audited; the same switch again changes
    // nothing; PvP stays as it was.
    assert!(worlds.iter().all(|world| world.protection), "on by default");
    let protection: WorldProtectionReport = admin
        .call_as(&Request::WorldProtection(WorldProtectionParams {
            world: hub.clone(),
            enabled: false,
        }))
        .await
        .unwrap();
    assert!(protection.changed && !protection.world.protection && protection.world.pvp);
    let row = last_audit(&mut admin).await;
    assert_eq!(
        (row.action.as_str(), row.note.as_deref()),
        ("world.protection", Some("protection off"))
    );
    let worlds: Vec<WorldSummary> = admin.call_as(&Request::WorldList).await.unwrap();
    assert!(
        worlds
            .iter()
            .any(|world| world.name == "hub" && !world.protection)
    );
    let again: WorldProtectionReport = admin
        .call_as(&Request::WorldProtection(WorldProtectionParams {
            world: hub.clone(),
            enabled: false,
        }))
        .await
        .unwrap();
    assert!(!again.changed);
    assert_eq!(
        (
            last_audit(&mut admin).await.note.as_deref(),
            again.world.protection
        ),
        (Some("protection off"), false),
        "no new row"
    );
    let no_such_world = admin
        .call(&Request::WorldAreas(WorldParams {
            world: WorldRef::Name(WorldName::new("nowhere").unwrap()),
        }))
        .await
        .unwrap_err();
    assert_eq!(no_such_world.rpc().unwrap().code, AdminError::NOT_FOUND);

    // audit.tail with a prefix, oldest first; every admin row names this process.
    let imports = audit(&mut admin, 100, Some("import.")).await;
    let actions: Vec<&str> = imports.iter().map(|row| row.action.as_str()).collect();
    assert!(actions.ends_with(&[
        "import.apply.dry_run",
        "import.apply",
        "import.cancel",
        "import.skip",
    ]));
    assert!(imports.windows(2).all(|pair| pair[0].id < pair[1].id));
    harness.stop().await;
}

/// Glyph id of an account denied while its first import was staged.
const PAUSED: u64 = 800_000_000_000_306;

/// An account whose first entrance was staged by the relay, then denied before trvd applied
/// it (trvd stopped in between).
fn prepare_denied_with_a_staged_first_import(store: &mut Store) {
    let admin = Actor::Admin { uid: 0, pid: 1 };
    let account = store
        .accounts()
        .allow(admin, &PAUSED.to_string(), Some("Paused"))
        .unwrap()
        .id;
    store
        .import()
        .stage(
            Actor::Server { pid: 1 },
            account,
            ImportKind::First,
            Some("STABLE-103-455-A-339046"),
            &[StagedRow::Character(Character {
                class_id: 3,
                level: 7,
                xp: 1,
                prestige: 0,
                gear: None,
            })],
        )
        .unwrap();
    store.accounts().deny(admin, account).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn denied_import_waits_for_allow() {
    let harness = Harness::start_with(Options {
        prepare: Some(Box::new(prepare_denied_with_a_staged_first_import)),
        ..Options::default()
    })
    .await;
    let mut admin = harness.admin().await;

    // Startup applies staged first imports, but not for a denied account.
    let accounts: Vec<AccountSummary> = admin.call_as(&Request::AccountList).await.unwrap();
    assert_eq!(accounts.len(), 1);
    assert!(!accounts[0].allowed);
    assert_eq!(accounts[0].import_state, ImportState::Staged);
    assert!(
        audit(&mut admin, 100, Some("import.apply_first"))
            .await
            .is_empty()
    );

    // Allowed again, its next login applies the import and is local.
    let allowed: AccountSummary = admin
        .call_as(&Request::AccountAllow(AccountAllowParams {
            glyph_account_id: GlyphAccountId::new(PAUSED.to_string()).unwrap(),
            display_name: None,
        }))
        .await
        .unwrap();
    assert_eq!(allowed.import_state, ImportState::Staged);
    assert!(
        as_login(&harness, PAUSED, "paused@example.invalid")
            .await
            .is_ok()
    );
    let status: ImportStatus = admin
        .call_as(&Request::ImportStatus(account(allowed.id.0)))
        .await
        .unwrap();
    assert_eq!(status.state, ImportState::Imported);
    assert_eq!(
        audit(&mut admin, 100, Some("import.apply_first"))
            .await
            .len(),
        1
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn denying_an_account_closes_its_session() {
    let harness = Harness::start().await;
    let glyph = 800_000_000_000_305;
    let account = harness.allow_and_skip(glyph, "Kicked").await;
    let mut player = enter(&harness, glyph, "kicked@example.invalid", 5).await;
    let mut admin = harness.admin().await;
    let _: AccountSummary = admin
        .call_as(&Request::AccountDeny(AccountParams {
            account: AccountRef::Id(AccountId(account)),
        }))
        .await
        .unwrap();
    assert!(player.world.closed().await.is_empty());
    assert!(player.as_conn.closed().await.is_empty());
    harness.wait_for_sessions(0).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn world_creation_has_no_port_limit() {
    let dir = short_tempdir();
    let store = Store::open(dir.path().join("trvd.db")).unwrap();
    let server = libretrvd::ServerBuilder::new(keys(), VERSION)
        .store(store)
        .hub_entry(synthetic_entry())
        .world_ports(0)
        .admin_socket(dir.path().join("a.sock"), None)
        .start()
        .await
        .unwrap();
    let mut admin = AdminClient::connect(server.admin_socket().unwrap())
        .await
        .unwrap();
    // 17 worlds with the hub: more than 16, so no fixed port count caps them.
    for n in 0..16 {
        let _: WorldSummary = admin
            .call_as(&Request::WorldCreate(WorldCreateParams {
                name: Some(WorldName::new(format!("world{n}")).unwrap()),
                kind: WorldKind::Adventure,
                seed: None,
                tier: None,
            }))
            .await
            .unwrap();
    }
    let mut ports: Vec<u16> = server.worlds().iter().map(|world| world.port).collect();
    ports.sort_unstable();
    ports.dedup();
    assert_eq!(ports.len(), 17, "each world on a port of its own");
    server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn account_named_by_display_name() {
    let mut harness = Harness::start_with(Options {
        prepare: Some(Box::new(prepare)),
        ..Options::default()
    })
    .await;
    let mut admin = harness.admin().await;
    let named = |name: &str| AccountParams {
        account: AccountRef::Name(DisplayName::new(name).unwrap()),
    };
    // "Staged" in any case names the staged account, as its id does.
    let accounts: Vec<AccountSummary> = admin.call_as(&Request::AccountList).await.unwrap();
    let by_name: ImportStatus = admin
        .call_as(&Request::ImportStatus(named("sTAGED")))
        .await
        .unwrap();
    assert_eq!(by_name.account.id, accounts[0].id);
    assert_eq!(by_name.state, ImportState::Staged);

    // No account with the name: not found, and the refusal does not repeat it.
    let missing = admin
        .call(&Request::AccountDeny(named("Zqnobody")))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        missing.contains("no account has that display name"),
        "{missing}"
    );
    assert!(!missing.contains("Zqnobody"), "{missing}");

    // Two accounts with one name: refused, naming neither; by id each still works.
    let second: AccountSummary = admin
        .call_as(&Request::AccountAllow(AccountAllowParams {
            glyph_account_id: GlyphAccountId::new("800000000000309").unwrap(),
            display_name: Some(DisplayName::new("other").unwrap()),
        }))
        .await
        .unwrap();
    let shared = admin
        .call(&Request::AccountDeny(named("Other")))
        .await
        .unwrap_err();
    let shared = shared.rpc().unwrap();
    assert_eq!(shared.code, AdminError::INVALID_PARAMS);
    assert!(shared.message.contains("2 accounts"), "{shared}");
    let denied: AccountSummary = admin
        .call_as(&Request::AccountDeny(account(second.id.0)))
        .await
        .unwrap();
    assert!(!denied.allowed);
    harness.stop().await;
}

/// Two listings of the staged account, the second bought by the other account.
const LISTED: [&str; 2] = [
    "0f8fad5b-d9cb-469f-a165-70867728950e",
    "7c9e6679-7425-40de-944b-e07fc1f90ae7",
];

fn prepare_listings(store: &mut Store) {
    use libretrv_store::{Expect, Held, Listing, ListingState};
    prepare(store);
    let ids: Vec<_> = (store.accounts().list().unwrap().iter())
        .map(|account| account.id)
        .collect();
    let (seller, buyer) = (ids[0], ids[1]);
    let now = i64::try_from(
        (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH))
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    for (slot, id) in (0..).zip(LISTED) {
        let listing = Listing {
            id: id.to_owned(),
            seller,
            slot,
            prefab: "item/zq_stone".into(),
            count: 2,
            data: None,
            currency: "item/crafting/flux".into(),
            price: 1_000,
            fee: 25,
            listed_at: now - 120_000,
            ends_at: now + 7 * 86_400_000,
            state: ListingState::Open,
            buyer: None,
            sold_at: None,
            owed: 0,
        };
        store.market().list(&Held::default(), &listing).unwrap();
    }
    let expect = Expect {
        buyer,
        prefab: "item/zq_stone",
        count: 2,
        price: 1_000,
        currency: "item/crafting/flux",
    };
    let held = Held::default();
    (store.market())
        .buy(&held, LISTED[1], &expect, 100, now, None)
        .unwrap();
}

/// `market.list` shows the listings by seller and state, `market.cancel`
/// revokes an open one with an audit row and refuses a sold, a revoked or a missing one, and
/// `trade.list` shows no post in use.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_admin_lists_and_revokes_listings() {
    use libretrv_admin::results::{ListingCancelled, ListingReport, TradePostReport};
    use libretrv_admin::{ListingStateName, MarketCancelParams, MarketListParams};

    let mut harness = Harness::start_with(Options {
        prepare: Some(Box::new(prepare_listings)),
        ..Options::default()
    })
    .await;
    let mut admin = harness.admin().await;
    let list = |state| {
        Request::MarketList(MarketListParams {
            account: None,
            state,
        })
    };
    let all: Vec<ListingReport> = admin.call_as(&list(None)).await.unwrap();
    let shown: Vec<(&str, u32, ListingStateName)> = (all.iter())
        .map(|listing| (listing.id.as_str(), listing.slot, listing.state))
        .collect();
    assert_eq!(
        shown,
        [
            (LISTED[0], 0, ListingStateName::Open),
            (LISTED[1], 1, ListingStateName::Sold),
        ]
    );
    let sold: Vec<ListingReport> =
        (admin.call_as(&list(Some(ListingStateName::Sold))).await).unwrap();
    assert_eq!(sold.len(), 1);

    let cancel = |listing: &str| {
        let listing = listing.to_owned();
        Request::MarketCancel(MarketCancelParams { listing })
    };
    let revoked: ListingCancelled = admin.call_as(&cancel(LISTED[0])).await.unwrap();
    assert_eq!(revoked.listing.state, ListingStateName::Revoked);
    assert!(!revoked.told, "its seller is in no world");
    let row = last_audit(&mut admin).await;
    assert_eq!(
        (row.action.as_str(), row.note.as_deref()),
        ("market.cancel", Some(&LISTED[0][..8]))
    );
    for (listing, code) in [
        (LISTED[0], AdminError::INVALID_STATE),
        (LISTED[1], AdminError::INVALID_STATE),
        (
            "00000000-0000-4000-8000-000000000000",
            AdminError::NOT_FOUND,
        ),
    ] {
        let refused = admin.call(&cancel(listing)).await.unwrap_err();
        assert_eq!(refused.rpc().unwrap().code, code, "{listing}");
    }
    let open: Vec<ListingReport> =
        (admin.call_as(&list(Some(ListingStateName::Open))).await).unwrap();
    assert!(open.is_empty());

    let posts: Vec<TradePostReport> = admin.call_as(&Request::TradeList).await.unwrap();
    assert!(posts.is_empty());
    harness.stop().await;
}

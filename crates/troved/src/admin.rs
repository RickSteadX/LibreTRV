//! The admin endpoint's backend: every `trove-admin` method over the store, the world host, the
//! session registry and the pending-login list.
//!
//! Every store call runs on the store thread, so admin requests never block the runtime. The
//! actor of every audit row is the kernel-reported peer of the admin socket (`SO_PEERCRED`),
//! never anything the request says. Two rules the store leaves to troved are enforced here:
//! an account must be allowed before any import step that touches its profile (`arm`, `apply`,
//! `skip`), checked in the same store job as the step; and `account deny` also ends the
//! account's live session and revokes a login of it that is past its store check
//! ([`crate::sessions::Registry::deny`]).
//!
//! The world methods (`world.create`, `world.reset`, `world.protect`, `world.unprotect`,
//! `world.areas`, `world.list`) go through trove-world's registry in the world host, never to the
//! store alone: a protected area is then enforced, and a removed one lifted, on the live world at
//! once, and a reset also drops the edits a live world holds in memory, which the next flush would
//! otherwise write back.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::SystemTime;

use serde_json::Value;
use tracing::{error, info};
use trove_admin::results::{
    AccountLabel, AccountSummary, ApplyReport, AuditEntry, ImportStatus, ProtectedArea,
    ServerStatus, SessionInfo, TableChanges, WorldResetReport, WorldSummary,
};
use trove_admin::types::mask_identifier;
use trove_admin::{AdminBackend, AdminError, Request, Timestamp, WorldRef, to_result};
use trove_store::{
    Account, AccountId, Actor, ApplyMode, ApplyOptions, ImportState, ProfileTable, Store,
    StoreError, World, WorldId, WorldKind,
};
use trove_world::WorldError;

use crate::server::Shared;
use crate::token::fill_random;
use crate::world::host::WorldHost;

/// troved's [`AdminBackend`].
pub(crate) struct Backend {
    shared: Arc<Shared>,
}

impl Backend {
    pub(crate) fn new(shared: Arc<Shared>) -> Self {
        Self { shared }
    }

    async fn store<T, F>(&self, job: F) -> Result<T, AdminError>
    where
        F: FnOnce(&mut Store) -> Result<T, JobError> + Send + 'static,
        T: Send + 'static,
    {
        self.shared
            .store
            .call(job)
            .await
            .map_err(|gone| AdminError::internal(gone.to_string()))?
            .map_err(JobError::into_admin)
    }

    /// Runs `job` on the world host, with the store it writes.
    async fn world<T, F>(&self, job: F) -> Result<T, AdminError>
    where
        F: FnOnce(&mut Store, &mut WorldHost) -> Result<T, JobError> + Send + 'static,
        T: Send + 'static,
    {
        self.shared
            .store
            .call_world(job)
            .await
            .map_err(|gone| AdminError::internal(gone.to_string()))?
            .map_err(JobError::into_admin)
    }
}

/// What a store job of an admin request can fail with.
enum JobError {
    Store(StoreError),
    /// trove-world refused or failed.
    World(WorldError),
    /// An import step on an account that is not allowed.
    Denied(AccountId),
    /// A world named in the request does not exist.
    NoWorldNamed(String),
}

impl From<StoreError> for JobError {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

impl From<WorldError> for JobError {
    fn from(error: WorldError) -> Self {
        match error {
            WorldError::Store(error) => Self::Store(error),
            other => Self::World(other),
        }
    }
}

impl JobError {
    fn into_admin(self) -> AdminError {
        match self {
            Self::Store(error) => store_error(error),
            Self::World(error) => world_error(error),
            Self::Denied(account) => AdminError::invalid_state(format!(
                "account #{account} is denied; allow it again before any import step"
            )),
            Self::NoWorldNamed(name) => {
                AdminError::not_found(format!("no world is named {name:?}"))
            }
        }
    }
}

/// The audit actor for an admin peer.
fn actor(peer: trove_admin::Actor) -> Actor {
    Actor::Admin {
        uid: peer.uid,
        pid: peer
            .pid
            .and_then(|pid| u32::try_from(pid).ok())
            .unwrap_or(0),
    }
}

/// Maps a store error to an admin error. Store messages name local ids only.
fn store_error(error: StoreError) -> AdminError {
    match error {
        StoreError::AccountNotFound(id) => {
            AdminError::not_found(format!("account #{id} does not exist"))
        }
        StoreError::WorldNotFound(id) => {
            AdminError::not_found(format!("world #{id} does not exist"))
        }
        StoreError::AreaNotFound(id) => {
            AdminError::not_found(format!("protected area #{id} does not exist"))
        }
        StoreError::WorldNameTaken(name) => {
            AdminError::invalid_state(format!("a world named {name:?} already exists"))
        }
        StoreError::InvalidTransition {
            account,
            from,
            action,
        } => AdminError::invalid_state(format!(
            "account #{account}: import {action} is not possible in import state {from}"
        )),
        StoreError::AdminRequired { action, .. } => {
            AdminError::forbidden(format!("import {action} is admin-only"))
        }
        StoreError::InvalidStaging(message) => AdminError::invalid_state(message),
        StoreError::InvalidInput(message) => AdminError::invalid_params(message),
        other => {
            error!(error = %other, "store failure during an admin request");
            AdminError::internal("the store failed; see troved's log")
        }
    }
}

/// Maps a trove-world error to an admin error. Its messages name local ids only.
fn world_error(error: WorldError) -> AdminError {
    match error {
        WorldError::Store(error) => store_error(error),
        WorldError::UnknownWorld(id) => {
            AdminError::not_found(format!("world #{id} does not exist"))
        }
        WorldError::AdminRequired { action, .. } => {
            AdminError::forbidden(format!("{action} is admin-only"))
        }
        WorldError::InvalidConfig(message) => AdminError::invalid_params(message),
        WorldError::UnsupportedKind { world, kind } => AdminError::invalid_state(format!(
            "world #{world} is a {kind} world, which troved does not run"
        )),
        other => {
            error!(error = %other, "world failure during an admin request");
            AdminError::internal("the world failed; see troved's log")
        }
    }
}

/// Refuses an import step on an account that is not allowed (the store does not check).
fn ensure_allowed(store: &mut Store, account: AccountId) -> Result<Account, JobError> {
    let found = store
        .accounts()
        .get(account)?
        .ok_or(StoreError::AccountNotFound(account))?;
    if found.allowed {
        Ok(found)
    } else {
        Err(JobError::Denied(account))
    }
}

fn local_account(id: trove_admin::AccountId) -> AccountId {
    AccountId(i64::try_from(id.0).unwrap_or(i64::MAX))
}

fn admin_account(id: AccountId) -> trove_admin::AccountId {
    trove_admin::AccountId(u64::try_from(id.0).unwrap_or(0))
}

fn timestamp(at: time::OffsetDateTime) -> Timestamp {
    Timestamp::from_system_time(SystemTime::from(at)).unwrap_or_else(Timestamp::now)
}

fn import_state(state: ImportState) -> trove_admin::ImportState {
    match state {
        ImportState::Never => trove_admin::ImportState::Never,
        ImportState::Armed => trove_admin::ImportState::Armed,
        ImportState::Staged(_) => trove_admin::ImportState::Staged,
        ImportState::Imported => trove_admin::ImportState::Imported,
    }
}

fn label(account: &Account) -> AccountLabel {
    AccountLabel {
        id: admin_account(account.id),
        label: account.display_name.clone(),
    }
}

fn summary(account: &Account) -> AccountSummary {
    AccountSummary {
        id: admin_account(account.id),
        label: account.display_name.clone(),
        masked_glyph_id: mask_identifier(account.glyph_account_id()),
        allowed: account.allowed,
        import_state: import_state(account.import_state),
        imported_at: account.imported_at.map(timestamp),
    }
}

fn status_of(store: &mut Store, account: AccountId) -> Result<ImportStatus, JobError> {
    let found = store
        .accounts()
        .get(account)?
        .ok_or(StoreError::AccountNotFound(account))?;
    let mut staged_rows = BTreeMap::new();
    for row in store.import().staged(account)? {
        *staged_rows
            .entry(row.table().as_str().to_owned())
            .or_insert(0u64) += 1;
    }
    Ok(ImportStatus {
        account: label(&found),
        state: import_state(found.import_state),
        imported_at: found.imported_at.map(timestamp),
        imported_from_build: found.imported_from_build.clone(),
        staged_rows,
    })
}

fn admin_kind(kind: WorldKind) -> Option<trove_admin::WorldKind> {
    match kind {
        WorldKind::Hub => Some(trove_admin::WorldKind::Hub),
        WorldKind::Adventure => Some(trove_admin::WorldKind::Adventure),
        // trove-admin has no cornerstone kind yet, and troved never creates such worlds.
        WorldKind::Cornerstone => None,
    }
}

fn store_kind(kind: trove_admin::WorldKind) -> WorldKind {
    match kind {
        trove_admin::WorldKind::Hub => WorldKind::Hub,
        trove_admin::WorldKind::Adventure => WorldKind::Adventure,
    }
}

/// Seeds are stored as i64; the admin API shows the same 64 bits as u64.
fn seed_out(seed: Option<i64>) -> u64 {
    seed.map_or(0, |seed| u64::from_ne_bytes(seed.to_ne_bytes()))
}

fn seed_in(seed: u64) -> i64 {
    i64::from_ne_bytes(seed.to_ne_bytes())
}

fn resolve_world(store: &mut Store, world: &WorldRef) -> Result<World, JobError> {
    match world {
        WorldRef::Id(id) => {
            let id = WorldId(i64::try_from(id.0).unwrap_or(i64::MAX));
            Ok(store
                .worlds()
                .get(id)?
                .ok_or(StoreError::WorldNotFound(id))?)
        }
        WorldRef::Name(name) => store
            .worlds()
            .get_by_name(name.as_str())?
            .ok_or_else(|| JobError::NoWorldNamed(name.as_str().to_owned())),
    }
}

fn area(area: &trove_store::ProtectedArea) -> Result<ProtectedArea, AdminError> {
    let aabb = trove_admin::Aabb::new(area.bounds.min(), area.bounds.max())
        .map_err(|invalid| AdminError::internal(invalid.message().to_owned()))?;
    Ok(ProtectedArea {
        id: trove_admin::AreaId(u64::try_from(area.id.0).unwrap_or(0)),
        world_id: trove_admin::WorldId(u64::try_from(area.world_id.0).unwrap_or(0)),
        aabb,
        label: area.label.clone(),
        created_at: timestamp(area.created_at),
    })
}

/// A world as `world.list` shows it; `None` for a kind trove-admin has no name for.
fn world_summary(world: &World, areas: usize, players: usize) -> Option<WorldSummary> {
    let kind = admin_kind(world.kind)?;
    Some(WorldSummary {
        id: trove_admin::WorldId(u64::try_from(world.id.0).unwrap_or(0)),
        name: world.name.clone(),
        kind,
        seed: seed_out(world.seed),
        areas: u32::try_from(areas).unwrap_or(u32::MAX),
        players: u32::try_from(players).unwrap_or(u32::MAX),
    })
}

/// A world's summary read on the world host: its areas in the store, its live players.
fn summary_on_host(
    store: &mut Store,
    host: &WorldHost,
    world: &World,
) -> Result<Option<WorldSummary>, JobError> {
    let areas = store.worlds().protected_areas(world.id)?.len();
    Ok(world_summary(world, areas, host.player_count(world.id)))
}

impl Backend {
    fn status(&self) -> ServerStatus {
        let sessions = self
            .shared
            .registry
            .summaries()
            .into_iter()
            .map(|session| SessionInfo {
                account: AccountLabel {
                    id: admin_account(session.account.id),
                    label: session.account.label,
                },
                world: session.world_name,
                connected_since: Timestamp::from_system_time(session.started)
                    .unwrap_or_else(Timestamp::now),
            })
            .collect();
        ServerStatus {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            uptime_s: self.shared.started.elapsed().as_secs(),
            build_profile: self.shared.build_profile.clone(),
            roles: vec!["as".to_owned(), "world".to_owned(), "admin".to_owned()],
            sessions,
        }
    }

    async fn allow(
        &self,
        actor: Actor,
        glyph: String,
        name: Option<String>,
    ) -> Result<AccountSummary, AdminError> {
        let account = self
            .store(move |store| Ok(store.accounts().allow(actor, &glyph, name.as_deref())?))
            .await?;
        if let Ok(numeric) = account.glyph_account_id().parse::<u64>() {
            self.shared.pending.remove(numeric);
        }
        Ok(summary(&account))
    }

    async fn handle_request(
        &self,
        peer: trove_admin::Actor,
        request: Request,
    ) -> Result<Value, AdminError> {
        let actor = actor(peer);
        match request {
            Request::Status => to_result(&self.status()),
            Request::AccountList => {
                let accounts = self.store(|store| Ok(store.accounts().list()?)).await?;
                to_result(&accounts.iter().map(summary).collect::<Vec<_>>())
            }
            Request::AccountAllow(params) => {
                let glyph = params.glyph_account_id.expose().to_owned();
                let name = params.display_name.map(String::from);
                to_result(&self.allow(actor, glyph, name).await?)
            }
            Request::AccountDeny(params) => {
                let id = local_account(params.account.id());
                let account = self
                    .store(move |store| Ok(store.accounts().deny(actor, id)?))
                    .await?;
                // After the store change: a login of the account already past its store check
                // is revoked, and its sessions end.
                let glyph = account.glyph_account_id().parse::<u64>().ok();
                let ended = self
                    .shared
                    .registry
                    .deny(glyph, id, "the account was denied");
                if ended > 0 {
                    info!(account = %id, "denied account's session closed");
                }
                to_result(&summary(&account))
            }
            Request::AccountPending => to_result(&self.shared.pending.list()),
            Request::AccountAllowPending(params) => {
                let glyph = self.shared.pending.lookup(&params.token).ok_or_else(|| {
                    AdminError::not_found(format!(
                        "no pending login has token {} (see account.pending)",
                        params.token
                    ))
                })?;
                let name = params.display_name.map(String::from);
                to_result(&self.allow(actor, glyph.to_string(), name).await?)
            }
            Request::ImportStatus(params) => {
                let id = local_account(params.account.id());
                to_result(&self.store(move |store| status_of(store, id)).await?)
            }
            Request::ImportArm(params) => {
                let id = local_account(params.account.id());
                let status = self
                    .store(move |store| {
                        ensure_allowed(store, id)?;
                        store.import().arm(actor, id)?;
                        status_of(store, id)
                    })
                    .await?;
                to_result(&status)
            }
            Request::ImportCancel(params) => {
                let id = local_account(params.account.id());
                let status = self
                    .store(move |store| {
                        store.import().cancel(actor, id)?;
                        status_of(store, id)
                    })
                    .await?;
                to_result(&status)
            }
            Request::ImportSkip(params) => {
                let id = local_account(params.account.id());
                let status = self
                    .store(move |store| {
                        ensure_allowed(store, id)?;
                        store.import().skip(actor, id)?;
                        status_of(store, id)
                    })
                    .await?;
                to_result(&status)
            }
            Request::ImportApply(params) => {
                let id = local_account(params.account.id());
                let options = ApplyOptions {
                    mode: match params.mode {
                        trove_admin::MergeMode::Merge => ApplyMode::Merge,
                        trove_admin::MergeMode::RemoteWins => ApplyMode::RemoteWins,
                    },
                    include_cornerstone: params.include_cornerstone,
                    dry_run: params.dry_run,
                };
                let (account, report) = self
                    .store(move |store| {
                        let account = ensure_allowed(store, id)?;
                        let report = store.import().apply(actor, id, options)?;
                        Ok((account, report))
                    })
                    .await?;
                let tables = ProfileTable::ALL
                    .iter()
                    .filter_map(|table| {
                        let counts = report.counts(*table);
                        (counts.total() > 0).then(|| TableChanges {
                            table: table.as_str().to_owned(),
                            added: u64::from(counts.added),
                            replaced: u64::from(counts.replaced),
                            kept_local: u64::from(counts.kept_local),
                            unchanged: u64::from(counts.unchanged),
                        })
                    })
                    .collect();
                to_result(&ApplyReport {
                    account: label(&account),
                    dry_run: params.dry_run,
                    mode: params.mode,
                    include_cornerstone: params.include_cornerstone,
                    tables,
                    cornerstone_revision: report.cornerstone_revision.map(u64::from),
                })
            }
            Request::WorldList => {
                let summaries: Vec<WorldSummary> = self
                    .world(|store, host| {
                        let mut listed = Vec::new();
                        for world in store.worlds().list()? {
                            listed.extend(summary_on_host(store, host, &world)?);
                        }
                        Ok(listed)
                    })
                    .await?;
                to_result(&summaries)
            }
            Request::WorldCreate(params) => self.create_world(actor, params).await,
            Request::WorldReset(params) => {
                let (summary, removed) = self
                    .world(move |store, host| {
                        let world = resolve_world(store, &params.world)?;
                        let removed = host.reset(store, actor, world.id)?;
                        Ok((summary_on_host(store, host, &world)?, removed))
                    })
                    .await?;
                let world = summary
                    .ok_or_else(|| AdminError::internal("cornerstone worlds are not listed"))?;
                to_result(&WorldResetReport {
                    world,
                    chunk_edits_removed: u64::try_from(removed).unwrap_or(u64::MAX),
                })
            }
            Request::WorldProtect(params) => {
                let bounds = trove_store::Aabb::new(params.aabb.min(), params.aabb.max())
                    .map_err(|invalid| AdminError::invalid_params(invalid.to_string()))?;
                let created = self
                    .world(move |store, host| {
                        let world = resolve_world(store, &params.world)?;
                        let id =
                            host.protect(store, actor, world.id, bounds, params.label.as_deref())?;
                        let areas = store.worlds().protected_areas(world.id)?;
                        Ok(areas
                            .into_iter()
                            .find(|area| area.id == id)
                            .ok_or(StoreError::AreaNotFound(id))?)
                    })
                    .await?;
                to_result(&area(&created)?)
            }
            Request::WorldUnprotect(params) => {
                let area_id =
                    trove_store::AreaId(i64::try_from(params.area_id.0).unwrap_or(i64::MAX));
                let removed = self
                    .world(move |store, host| {
                        let world = resolve_world(store, &params.world)?;
                        let belongs = store
                            .worlds()
                            .protected_areas(world.id)?
                            .iter()
                            .any(|area| area.id == area_id);
                        if !belongs {
                            return Err(StoreError::AreaNotFound(area_id).into());
                        }
                        Ok(host.unprotect(store, actor, area_id)?)
                    })
                    .await?;
                to_result(&area(&removed)?)
            }
            Request::WorldAreas(params) => {
                // Read on the world host, where every change of them is made.
                let areas = self
                    .world(move |store, _host| {
                        let world = resolve_world(store, &params.world)?;
                        Ok(store.worlds().protected_areas(world.id)?)
                    })
                    .await?;
                let areas = areas.iter().map(area).collect::<Result<Vec<_>, _>>()?;
                to_result(&areas)
            }
            Request::AuditTail(params) => {
                let n = usize::try_from(params.n).unwrap_or(usize::MAX);
                let prefix = params.action_prefix;
                let rows = self
                    .store(move |store| Ok(store.audit().tail(n, prefix.as_deref())?))
                    .await?;
                let daemon_uid = self.shared.daemon_uid;
                let entries: Vec<AuditEntry> = rows
                    .into_iter()
                    .map(|row| {
                        let (uid, pid) = match row.actor {
                            Actor::Admin { uid, pid } => (uid, pid),
                            Actor::Server { pid } => (daemon_uid, pid),
                        };
                        AuditEntry {
                            id: u64::try_from(row.id).unwrap_or(0),
                            ts: timestamp(row.ts),
                            actor_uid: uid,
                            actor_pid: i32::try_from(pid).ok(),
                            action: row.action,
                            target: row.target,
                            before_hash: row.before_hash,
                            after_hash: row.after_hash,
                            note: row.note,
                        }
                    })
                    .collect();
                to_result(&entries)
            }
        }
    }

    async fn create_world(
        &self,
        actor: Actor,
        params: trove_admin::WorldCreateParams,
    ) -> Result<Value, AdminError> {
        let worlds = &self.shared.worlds;
        let _creating = worlds.creation_lock().lock().await;
        let name = params.name.as_str().to_owned();
        let lookup = name.clone();
        let taken = self
            .store(move |store| Ok(store.worlds().get_by_name(&lookup)?))
            .await?;
        if taken.is_some() {
            return Err(AdminError::invalid_state(format!(
                "a world named {name:?} already exists"
            )));
        }
        let slot = worlds.next_slot().ok_or_else(|| {
            AdminError::invalid_state(format!(
                "all {} world ports are in use (world.port_count)",
                worlds.capacity()
            ))
        })?;
        let bound = worlds.bind(slot).await.map_err(|error| {
            error!(%error, "cannot bind the new world's port");
            AdminError::internal(format!("{error}"))
        })?;
        let seed = match params.seed {
            Some(seed) => seed,
            None => {
                let mut bytes = [0u8; 8];
                fill_random(&mut bytes).map_err(|error| AdminError::internal(error.to_string()))?;
                u64::from_le_bytes(bytes)
            }
        };
        let kind = store_kind(params.kind);
        let hosted = self
            .world(move |store, host| {
                Ok(host.create_world(store, actor, &name, kind, Some(seed_in(seed)))?)
            })
            .await?;
        let world = hosted.world;
        let Some(spawn) = hosted.spawn else {
            return Err(AdminError::internal(
                "the world was created but cannot be loaded; see troved's log",
            ));
        };
        let instance = worlds.start(&self.shared, world.clone(), spawn, slot, bound);
        info!(world = %world.id, port = instance.port, "world created by an admin");
        let areas = self
            .store(move |store| Ok(store.worlds().protected_areas(world.id)?.len()))
            .await?;
        let summary = world_summary(&instance.world, areas, 0)
            .ok_or_else(|| AdminError::internal("unexpected world kind"))?;
        to_result(&summary)
    }
}

impl AdminBackend for Backend {
    async fn handle(
        &self,
        actor: trove_admin::Actor,
        request: Request,
    ) -> Result<Value, AdminError> {
        self.handle_request(actor, request).await
    }
}

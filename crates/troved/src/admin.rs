//! The admin endpoint's backend: every `trove-admin` method over the store, the world host, the
//! session registry and the pending-login list.
//!
//! Every store call runs on the store thread, so admin requests never block the runtime. The
//! actor of every audit row is the kernel-reported peer of the admin socket (`SO_PEERCRED`),
//! never anything the request says. Two rules the store leaves to troved are enforced here:
//! an account must be allowed before any import step that touches its profile (`arm`, `apply`,
//! `skip`), checked in the same store job as the step; and `account deny` also ends the
//! account's live session and revokes a login of it that is past its store check
//! ([`crate::sessions::Registry::deny`]). `account.reset_profile` is refused while the account has
//! a session or a player in a world, so that nothing in memory is saved over the wipe.
//!
//! The world methods (`world.create`, `world.reset`, `world.protect`, `world.unprotect`,
//! `world.areas`, `world.list`) go through trove-world's registry in the world host, never to the
//! store alone: a protected area is then enforced, and a removed one lifted, on the live world at
//! once, and a reset also drops the edits a live world holds in memory, which the next flush would
//! otherwise write back.
//!
//! The item methods (`inventory.grant`, `inventory.remove`, `inventory.list`, `gear.grant`,
//! `gem.grant`) go through trove-world's registry in the world host too
//! ([`WorldHost::grant_items`], [`WorldHost::take_items`], [`WorldHost::held_items`]): the
//! inventory's rules decide where items go and what is refused, a player in a world sees the
//! change at once, and an account in no world has it stored for its next login. Each change is
//! audited after it, naming the account. A granted piece of gear is rolled at its rarity and level
//! (`trove_world::gear::roll`, troved's ranges); a gem has its tier (the prefab's unless the
//! request names one) and a level the tier has (the install's `gem_upgradedata`), and no stat
//! until gear step 11 rolls them.
//!
//! The puppet methods (`puppet.add`, `puppet.list`, `puppet.status`, `puppet.act`,
//! `puppet.remove`) go to [`crate::world::puppets::Puppets`]. Puppets live in memory, so the audit
//! row of a change to one is written after the change, not in its transaction; they are logged by
//! puppet id and action name only.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::SystemTime;

use serde_json::Value;
use tracing::{error, info};
use trove_admin::results::{
    AccountLabel, AccountSummary, ApplyReport, AuditEntry, HeldItem, ImportStatus, InventoryReport,
    MessageCount, ProfileResetReport, ProtectedArea, PuppetStatus, SeenMob, ServerStatus,
    SessionInfo, TableChanges, WorldProtectionReport, WorldPvpReport, WorldResetReport,
    WorldSummary,
};
use trove_admin::types::mask_identifier;
use trove_admin::{
    AccountRef, AdminBackend, AdminError, ContainerName, Request, Timestamp, WorldRef, to_result,
};
use trove_store::{
    Account, AccountId, Actor, ApplyMode, ApplyOptions, AuditRecord, ImportState, ProfileTable,
    Store, StoreError, World, WorldId, WorldKind,
};
use trove_world::inventory::{ContainerKind, GemData, InventoryRefusal, ItemData};
use trove_world::worlds::ZoneLevel;
use trove_world::{GrantError, HeldChange, ItemStack, WorldError};

use crate::server::Shared;
use crate::token::fill_random;
use crate::world::host::WorldHost;
use crate::world::puppets::{FollowTarget, PuppetAction, PuppetError, PuppetReport, PuppetSpec};

/// troved's [`AdminBackend`].
pub(crate) struct Backend {
    shared: Arc<Shared>,
}

impl Backend {
    pub(crate) fn new(shared: Arc<Shared>) -> Self {
        Self { shared }
    }

    /// The local id of the account `account` names ([`resolve_account`]).
    async fn account_id(&self, account: AccountRef) -> Result<AccountId, AdminError> {
        match account {
            AccountRef::Id(id) => Ok(local_account(id)),
            name @ AccountRef::Name(_) => {
                self.store(move |store| resolve_account(store, &name)).await
            }
        }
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

impl Backend {
    /// Gives `stack` to account `id`'s player (`inventory.grant`, `gear.grant`, `gem.grant`,
    /// [`WorldHost::grant_items`]), audited as `action` with `note`; returns the slots that
    /// changed.
    async fn grant(
        &self,
        actor: Actor,
        action: &'static str,
        id: AccountId,
        stack: ItemStack,
        note: String,
    ) -> Result<Value, AdminError> {
        let report = self
            .world(move |store, host| {
                let account = existing(store, id)?;
                let change = host.grant_items(store, actor, action, id, &[stack], &note)?;
                Ok(changed_report(&account, &change))
            })
            .await?;
        to_result(&report)
    }
}

/// The account `id`, which must exist.
fn existing(store: &mut Store, id: AccountId) -> Result<Account, JobError> {
    Ok(store
        .accounts()
        .get(id)?
        .ok_or(StoreError::AccountNotFound(id))?)
}

/// The container an admin names.
fn container_kind(name: ContainerName) -> ContainerKind {
    match name {
        ContainerName::Bag => ContainerKind::Adventure,
        ContainerName::Build => ContainerKind::Build,
        ContainerName::Class => ContainerKind::Class,
        ContainerName::Currency => ContainerKind::Currency,
        ContainerName::Geode => ContainerKind::Geode,
        ContainerName::Discovery => ContainerKind::Discovery,
        ContainerName::Modules => ContainerKind::Modules,
        ContainerName::Gems => ContainerKind::Gems,
        ContainerName::Chest1 => ContainerKind::PersonalChest1,
        ContainerName::Chest2 => ContainerKind::PersonalChest2,
        ContainerName::Chest3 => ContainerKind::PersonalChest3,
        ContainerName::Chest4 => ContainerKind::PersonalChest4,
        ContainerName::Chest5 => ContainerKind::PersonalChest5,
        ContainerName::Chest6 => ContainerKind::PersonalChest6,
        ContainerName::Deleted => ContainerKind::Deleted,
        ContainerName::Overflow => ContainerKind::Overflow,
    }
}

/// The admin's name of a container; `None` for the ability bar, which the builder fills.
fn container_name(kind: ContainerKind) -> Option<ContainerName> {
    ContainerName::ALL
        .into_iter()
        .find(|name| container_kind(*name) == kind)
}

/// The report of an item change: every slot it changed, as it holds now.
fn changed_report(account: &Account, change: &HeldChange) -> InventoryReport {
    let slots = change
        .update
        .changes
        .iter()
        .filter_map(|changed| Some((container_name(changed.container)?, changed)))
        .flat_map(|(container, changed)| {
            changed.slots.iter().filter_map(move |(at, slot)| {
                Some(HeldItem {
                    container,
                    slot: u32::try_from(*at).ok()?,
                    prefab: slot.as_ref().map(|slot| slot.item.prefab.clone()),
                    count: slot.as_ref().map_or(0, |slot| slot.count),
                })
            })
        })
        .collect();
    InventoryReport {
        account: label(account),
        online: change.online,
        slots,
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
    /// No account carries the display name the request names.
    NoAccountNamed,
    /// More than one account carries the display name the request names: how many.
    AccountNameShared(usize),
    /// The inventory's rules refuse an item change.
    Items(InventoryRefusal),
    /// `gear.grant` or `gem.grant` names an item of another kind: what the prefab is not.
    NotOfKind(&'static str),
    /// `gem.grant` names a tier the game lacks (no highest level) or a level above the tier's
    /// highest.
    GemLevel {
        tier: i64,
        highest: Option<i64>,
    },
}

impl From<GrantError> for JobError {
    fn from(error: GrantError) -> Self {
        match error {
            GrantError::Refused(refusal) => Self::Items(refusal),
            GrantError::World(error) => error.into(),
            other => Self::World(WorldError::InvalidContent(other.to_string())),
        }
    }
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
            Self::NoAccountNamed => {
                AdminError::not_found("no account has that display name (see account list)")
            }
            Self::AccountNameShared(count) => AdminError::invalid_params(format!(
                "{count} accounts have that display name; name the account by its id (see account \
                 list)"
            )),
            Self::Items(refusal) => match refusal {
                InventoryRefusal::UnknownItem => {
                    AdminError::not_found("the game has no item with that prefab")
                }
                InventoryRefusal::NoItem => AdminError::not_found("that slot holds nothing"),
                InventoryRefusal::NoContainer | InventoryRefusal::InvalidSlot => {
                    AdminError::not_found("the player has no such slot")
                }
                InventoryRefusal::NoRoom => {
                    AdminError::invalid_state("the player's container has no room for it")
                }
                InventoryRefusal::BadCount => {
                    AdminError::invalid_params("the slot holds fewer than that")
                }
                other => AdminError::invalid_state(other.to_string()),
            },
            Self::NotOfKind(what) => {
                AdminError::invalid_params(format!("that prefab is not {what}"))
            }
            Self::GemLevel { tier, highest } => AdminError::invalid_params(match highest {
                Some(highest) => format!("a gem of tier {tier} has levels 1 to {highest}"),
                None => format!("the game has no gem tier {tier}"),
            }),
        }
    }
}

/// A seed for a granted piece's roll (`trove_world::gear::roll`): the clock's nanoseconds, so that
/// each grant rolls its own values.
fn roll_seed() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_nanos() & u128::from(u64::MAX)).unwrap_or(0)
        })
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

/// The account `account` names: its id, or the one account whose display name is the name,
/// matched without regard to case (the request's name is never logged or repeated).
fn resolve_account(store: &mut Store, account: &AccountRef) -> Result<AccountId, JobError> {
    let name = match account {
        AccountRef::Id(id) => return Ok(local_account(*id)),
        AccountRef::Name(name) => name.as_str().to_lowercase(),
    };
    let named: Vec<AccountId> = store
        .accounts()
        .list()?
        .into_iter()
        .filter(|found| {
            found
                .display_name
                .as_deref()
                .is_some_and(|label| label.trim().to_lowercase() == name)
        })
        .map(|found| found.id)
        .collect();
    match named[..] {
        [id] => Ok(id),
        [] => Err(JobError::NoAccountNamed),
        _ => Err(JobError::AccountNameShared(named.len())),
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

/// Maps a puppet error to an admin error: an unknown puppet is not found, a refusal (an account
/// that is not allowed or already in a world, say) is the state's, and a troved shutting down is
/// internal, as for a store that is gone.
fn puppet_error(error: PuppetError) -> AdminError {
    match error {
        PuppetError::NotFound(_) => AdminError::not_found(error.to_string()),
        PuppetError::Refused(message) => AdminError::invalid_state(message),
        PuppetError::Gone => AdminError::internal(error.to_string()),
    }
}

/// The puppet's own form of an admin's action; for a move to another world, the world, which the
/// board moves it to ([`crate::world::puppets::Puppets::relocate`]).
fn puppet_action(action: trove_admin::PuppetAction) -> Result<PuppetAction, WorldRef> {
    use trove_admin::PuppetAction as Admin;
    Ok(match action {
        Admin::Goto { x, y, z } => PuppetAction::Goto { to: [x, y, z] },
        Admin::Teleport { x, y, z } => PuppetAction::Teleport { to: [x, y, z] },
        Admin::Face { yaw_degrees } => PuppetAction::Face { yaw_degrees },
        Admin::Stop => PuppetAction::Stop,
        Admin::Attack { seconds } => PuppetAction::Attack { seconds },
        Admin::Ability => PuppetAction::Ability,
        Admin::Shoot => PuppetAction::Shoot,
        Admin::Fight => PuppetAction::Fight,
        Admin::Follow { entity } => PuppetAction::Follow {
            target: match entity {
                trove_admin::EntityRef::Id(id) => FollowTarget::Entity(id),
                trove_admin::EntityRef::Name(name) => FollowTarget::Player(String::from(name)),
            },
        },
        Admin::Spawn { mob, count } => PuppetAction::Spawn {
            mob: String::from(mob),
            count: usize::try_from(count).unwrap_or(usize::MAX),
        },
        Admin::Despawn => PuppetAction::Despawn,
        Admin::Say { text, channel } => PuppetAction::Say {
            text: String::from(text),
            world: channel == trove_admin::ChatChannel::World,
        },
        Admin::Jump => PuppetAction::Jump,
        Admin::Emote { emote } => PuppetAction::Emote {
            emote: crate::protocol::EMOTES
                .iter()
                .find(|(_, name)| *name == emote.name())
                .map_or(0, |(number, _)| *number),
        },
        Admin::Class { class } => PuppetAction::Class {
            class: String::from(class),
        },
        Admin::Wander { radius } => PuppetAction::Wander { radius },
        Admin::Equip { prefab } => PuppetAction::Equip {
            prefab: prefab.as_str().to_owned(),
        },
        Admin::Style { style } => PuppetAction::Style {
            style: style.as_str().to_owned(),
            on: true,
        },
        Admin::Unstyle { style } => PuppetAction::Style {
            style: style.as_str().to_owned(),
            on: false,
        },
        Admin::World { world } => return Err(world),
    })
}

fn puppet_status(report: &PuppetReport) -> PuppetStatus {
    PuppetStatus {
        id: report.id,
        account: admin_account(report.account),
        entity: report.entity,
        world: trove_admin::WorldId(u64::try_from(report.world.0).unwrap_or(0)),
        visible: report.visible,
        position: report.position,
        yaw_degrees: report.yaw_degrees,
        mode: report.mode.to_owned(),
        health_percent: report.health_percent,
        hits_dealt: report.hits_dealt,
        damage_dealt: report.damage_dealt,
        kills: report.kills,
        hits_taken: report.hits_taken,
        mobs: report
            .mobs
            .iter()
            .map(|mob| SeenMob {
                entity: mob.entity,
                asset_path: mob.asset_path.clone(),
                position: mob.position,
                distance: mob.distance,
                health: mob.health,
                dying: mob.dying,
            })
            .collect(),
        received: report
            .received
            .iter()
            .map(|(name, count)| MessageCount {
                name: name.clone(),
                count: *count,
            })
            .collect(),
        note: report.note.clone(),
    }
}

/// Where a puppet plays, for its audit rows: local ids only, never its name.
fn puppet_audit_note(report: &PuppetReport) -> String {
    format!(
        "account:{} world:{}{}",
        report.account.0,
        report.world.0,
        if report.visible { " visible" } else { "" }
    )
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
        pvp: world.pvp,
        protection: world.protection,
        tier: world.tier,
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
                let id = self.account_id(params.account).await?;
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
            Request::AccountResetProfile(params) => {
                let id = self.account_id(params.account).await?;
                to_result(&self.reset_profile(actor, id).await?)
            }
            Request::ImportStatus(params) => {
                let id = self.account_id(params.account).await?;
                to_result(&self.store(move |store| status_of(store, id)).await?)
            }
            Request::ImportArm(params) => {
                let id = self.account_id(params.account).await?;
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
                let id = self.account_id(params.account).await?;
                let status = self
                    .store(move |store| {
                        store.import().cancel(actor, id)?;
                        status_of(store, id)
                    })
                    .await?;
                to_result(&status)
            }
            Request::ImportSkip(params) => {
                let id = self.account_id(params.account).await?;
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
                let id = self.account_id(params.account).await?;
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
            Request::WorldAssign(params) => self.assign_world(actor, params).await,
            Request::WorldTp(params) => self.world_tp(actor, params).await,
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
                    chunk_edits_removed: u64::try_from(removed.0).unwrap_or(u64::MAX),
                    objects_removed: u64::try_from(removed.1).unwrap_or(u64::MAX),
                })
            }
            Request::WorldPvp(params) => {
                let (summary, changed) = self
                    .world(move |store, host| {
                        let world = resolve_world(store, &params.world)?;
                        let changed = host.set_pvp(store, actor, world.id, params.enabled, None)?;
                        let world = store
                            .worlds()
                            .get(world.id)?
                            .ok_or(StoreError::WorldNotFound(world.id))?;
                        Ok((summary_on_host(store, host, &world)?, changed))
                    })
                    .await?;
                let world = summary
                    .ok_or_else(|| AdminError::internal("cornerstone worlds are not listed"))?;
                to_result(&WorldPvpReport { world, changed })
            }
            Request::WorldProtection(params) => {
                let (summary, changed) = self
                    .world(move |store, host| {
                        let world = resolve_world(store, &params.world)?;
                        let changed =
                            host.set_protection(store, actor, world.id, params.enabled, None)?;
                        let world = store
                            .worlds()
                            .get(world.id)?
                            .ok_or(StoreError::WorldNotFound(world.id))?;
                        Ok((summary_on_host(store, host, &world)?, changed))
                    })
                    .await?;
                let world = summary
                    .ok_or_else(|| AdminError::internal("cornerstone worlds are not listed"))?;
                to_result(&WorldProtectionReport { world, changed })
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
            Request::PuppetAdd(params) => self.add_puppet(actor, params).await,
            Request::PuppetList => {
                let reports = self.shared.puppets.list().await;
                to_result(&reports.iter().map(puppet_status).collect::<Vec<_>>())
            }
            Request::PuppetStatus(params) => {
                let report = self
                    .shared
                    .puppets
                    .report(params.puppet)
                    .await
                    .map_err(puppet_error)?;
                to_result(&puppet_status(&report))
            }
            Request::PuppetAct(params) => {
                let name = params.action.name();
                let report = match puppet_action(params.action) {
                    Ok(action) => self.shared.puppets.act(params.puppet, action).await,
                    Err(world) => {
                        let world = self
                            .store(move |store| resolve_world(store, &world))
                            .await?;
                        self.shared
                            .puppets
                            .relocate(&self.shared, params.puppet, world.id)
                            .await
                    }
                }
                .map_err(puppet_error)?;
                info!(
                    puppet = report.id,
                    action = name,
                    "puppet told to act by an admin"
                );
                self.audit_puppet(actor, "puppet.act", report.id, name.to_owned())
                    .await;
                to_result(&puppet_status(&report))
            }
            Request::PuppetRemove(params) => {
                let report = self
                    .shared
                    .puppets
                    .remove(params.puppet)
                    .await
                    .map_err(puppet_error)?;
                info!(puppet = report.id, "puppet removed by an admin");
                self.audit_puppet(
                    actor,
                    "puppet.remove",
                    report.id,
                    puppet_audit_note(&report),
                )
                .await;
                to_result(&puppet_status(&report))
            }
            Request::InventoryGrant(params) => {
                let id = self.account_id(params.account).await?;
                let stack = ItemStack::new(params.prefab.as_str(), params.count);
                let note = format!("{} of {}", params.count, params.prefab);
                self.grant(actor, "inventory.grant", id, stack, note).await
            }
            Request::GearGrant(params) => {
                let id = self.account_id(params.account).await?;
                let prefab = params.prefab.as_str().to_owned();
                let (rarity, level) = (i64::from(params.rarity), i64::from(params.level));
                let stack = self
                    .world(move |_, host| {
                        let items = &host.registry().content().items;
                        let def = items
                            .get(&prefab)
                            .ok_or(JobError::Items(InventoryRefusal::UnknownItem))?;
                        let data = trove_world::gear::roll(def, rarity, level, roll_seed())
                            .ok_or(JobError::NotOfKind("a piece of gear"))?;
                        Ok(ItemStack::new(def.path.clone(), 1).with_data(ItemData::Gear(data)))
                    })
                    .await?;
                let note = format!(
                    "1 of {} at rarity {} and level {}",
                    params.prefab, params.rarity, params.level
                );
                self.grant(actor, "gear.grant", id, stack, note).await
            }
            Request::GemGrant(params) => {
                let id = self.account_id(params.account).await?;
                let prefab = params.prefab.as_str().to_owned();
                let level = i64::from(params.level);
                let (stack, tier) = self
                    .world(move |_, host| {
                        let content = host.registry().content();
                        let def = content
                            .items
                            .get(&prefab)
                            .ok_or(JobError::Items(InventoryRefusal::UnknownItem))?;
                        let gem = def.gem.as_ref().ok_or(JobError::NotOfKind("a gem"))?;
                        // The prefab's tier unless the request names one; either must be a tier
                        // of the game, and the level within its levels.
                        let tier = params.tier.map_or(gem.tier, i64::from);
                        let highest = content.gem_tiers.highest_level(tier);
                        if highest.is_none_or(|highest| level > highest) {
                            return Err(JobError::GemLevel { tier, highest });
                        }
                        let data = GemData::granted(tier, level);
                        let stack =
                            ItemStack::new(def.path.clone(), 1).with_data(ItemData::Gem(data));
                        Ok((stack, tier))
                    })
                    .await?;
                let note = format!("1 of {} at tier {tier} and level {level}", params.prefab);
                self.grant(actor, "gem.grant", id, stack, note).await
            }
            Request::InventoryRemove(params) => {
                let id = self.account_id(params.account).await?;
                let kind = container_kind(params.container);
                let at = usize::try_from(params.slot).unwrap_or(usize::MAX);
                let report = self
                    .world(move |store, host| {
                        let account = existing(store, id)?;
                        let change = host.take_items(store, actor, id, kind, at, params.count)?;
                        Ok(changed_report(&account, &change))
                    })
                    .await?;
                to_result(&report)
            }
            Request::InventoryList(params) => {
                let id = self.account_id(params.account).await?;
                let report = self
                    .world(move |store, host| {
                        let account = existing(store, id)?;
                        let (held, online) = host.held_items(store, id)?;
                        let slots = held
                            .items()
                            .filter_map(|(kind, at, slot)| {
                                Some(HeldItem {
                                    container: container_name(kind)?,
                                    slot: u32::try_from(at).ok()?,
                                    prefab: Some(slot.item.prefab.clone()),
                                    count: slot.count,
                                })
                            })
                            .collect();
                        Ok(InventoryReport {
                            account: label(&account),
                            online,
                            slots,
                        })
                    })
                    .await?;
                to_result(&report)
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

    /// `account.reset_profile`: refused while the account has a session (a login, a player in a
    /// world or a puppet), whose in-memory state could be written back over the wipe; the world
    /// host's check and the wipe run in one job on the store thread, where players join.
    async fn reset_profile(
        &self,
        actor: Actor,
        id: AccountId,
    ) -> Result<ProfileResetReport, AdminError> {
        let online = || {
            AdminError::invalid_state(format!(
                "account #{id} is online; reset its profile once it has logged out (or `trovectl \
                 account deny` it first)"
            ))
        };
        if self
            .shared
            .registry
            .summaries()
            .iter()
            .any(|session| session.account.id == id)
        {
            return Err(online());
        }
        let reset = self
            .world(move |store, host| {
                if host.session_of_account(id).is_some() {
                    return Ok(None);
                }
                let account = store
                    .accounts()
                    .get(id)?
                    .ok_or(StoreError::AccountNotFound(id))?;
                // Inventory changes a failed write left unsaved must not come back over the wipe.
                host.discard_unsaved_items(id);
                let report = store.profile().reset(actor, id)?;
                Ok(Some((account, report)))
            })
            .await?;
        let (account, report) = reset.ok_or_else(online)?;
        info!(account = %id, removed = report.removed(), "profile reset by an admin");
        Ok(ProfileResetReport {
            account: label(&account),
            snapshot: report.snapshot,
            removed: [
                ("characters", report.characters),
                ("inventory", report.inventory),
                ("collections", report.collections),
                ("profile_meta", report.profile_meta),
                ("items", report.items),
            ]
            .into_iter()
            .map(|(table, rows)| (table.to_owned(), rows))
            .collect(),
        })
    }

    async fn add_puppet(
        &self,
        actor: Actor,
        params: trove_admin::PuppetAddParams,
    ) -> Result<Value, AdminError> {
        let world = match params.world {
            Some(world) => Some(
                self.store(move |store| Ok(resolve_world(store, &world)?.id))
                    .await?,
            ),
            None => None,
        };
        let spec = PuppetSpec {
            account: self.account_id(params.account).await?,
            world,
            name: params.name.map(String::from),
            visible: params.visible,
        };
        let report = self
            .shared
            .puppets
            .add(&self.shared, spec)
            .await
            .map_err(puppet_error)?;
        info!(puppet = report.id, "puppet added by an admin");
        self.audit_puppet(actor, "puppet.add", report.id, puppet_audit_note(&report))
            .await;
        to_result(&puppet_status(&report))
    }

    /// Writes the audit row of a change to puppet `puppet`, after the change: a puppet lives in
    /// memory, so the two cannot share a transaction. A failure is logged and leaves the change in
    /// place, so the admin is still told what troved now runs.
    async fn audit_puppet(&self, actor: Actor, action: &'static str, puppet: u32, note: String) {
        let written = self
            .store(move |store| {
                let target = format!("puppet:{puppet}");
                store.audit().record(
                    actor,
                    &AuditRecord {
                        action,
                        target: Some(&target),
                        note: Some(&note),
                        ..AuditRecord::default()
                    },
                )?;
                Ok(())
            })
            .await;
        if let Err(error) = written {
            error!(
                puppet,
                action,
                code = error.code,
                "the audit row of a puppet change could not be written"
            );
        }
    }

    async fn create_world(
        &self,
        actor: Actor,
        params: trove_admin::WorldCreateParams,
    ) -> Result<Value, AdminError> {
        let worlds = &self.shared.worlds;
        let _creating = worlds.creation_lock().lock().await;
        // A world of a tier takes its tier's name (trove_admin::Request::validate checked that
        // a world has a name or a tier).
        let tier = match params.tier {
            Some(tier) => Some(ZoneLevel::new(tier).ok_or_else(|| {
                AdminError::invalid_params(format!("the game has no tier {tier}"))
            })?),
            None => None,
        };
        let name = match (&params.name, tier) {
            (Some(name), _) => name.as_str().to_owned(),
            (None, Some(tier)) => tier.world_name(),
            (None, None) => return Err(AdminError::invalid_params("a world needs a name")),
        };
        let lookup = name.clone();
        let (taken, tier_taken) = self
            .store(move |store| {
                let tier_taken = match tier {
                    Some(tier) => store.worlds().by_tier(tier.get())?,
                    None => None,
                };
                Ok((store.worlds().get_by_name(&lookup)?, tier_taken))
            })
            .await?;
        if let Some(world) = tier_taken {
            return Err(AdminError::invalid_state(format!(
                "the world of tier {} exists already: #{} {:?}",
                params.tier.unwrap_or_default(),
                world.id,
                world.name
            )));
        }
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
            .world(move |store, host| match tier {
                // A world of a tier takes the seed's low 32 bits (trove_world::worlds::TierWorld).
                Some(tier) => Ok(host.create_tier_world(
                    store,
                    actor,
                    tier,
                    Some(u32::try_from(seed & u64::from(u32::MAX)).unwrap_or_default()),
                )?),
                None => Ok(host.create_world(store, actor, &name, kind, Some(seed_in(seed)))?),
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

impl Backend {
    /// `world.assign`: the account's next logins go to the world named, or back to the hub
    /// ([`crate::server::Shared::assign`]); in memory until troved restarts, audited as
    /// `world.assign` naming the account and the world by their local ids.
    async fn assign_world(
        &self,
        actor: Actor,
        params: trove_admin::WorldAssignParams,
    ) -> Result<Value, AdminError> {
        let (account, world) = self
            .store(move |store| {
                let account = resolve_account(store, &params.account)?;
                store
                    .accounts()
                    .get(account)?
                    .ok_or(StoreError::AccountNotFound(account))?;
                let world = match &params.world {
                    Some(world) => Some(resolve_world(store, world)?),
                    None => None,
                };
                Ok((account, world))
            })
            .await?;
        let summary = match &world {
            Some(world) => {
                let served = self
                    .shared
                    .worlds
                    .all()
                    .into_iter()
                    .any(|instance| instance.world.id == world.id);
                if !served {
                    return Err(AdminError::invalid_state(format!(
                        "world #{} {:?} is not served",
                        world.id, world.name
                    )));
                }
                let id = world.id;
                let areas = self
                    .store(move |store| Ok(store.worlds().protected_areas(id)?.len()))
                    .await?;
                Some(
                    world_summary(world, areas, 0)
                        .ok_or_else(|| AdminError::internal("unexpected world kind"))?,
                )
            }
            None => None,
        };
        self.shared
            .assign(account, world.as_ref().map(|world| world.id));
        let note = match &world {
            Some(world) => format!("world:{}", world.id.0),
            None => "hub".to_owned(),
        };
        let written = self
            .store(move |store| {
                let target = format!("account:{}", account.0);
                store.audit().record(
                    actor,
                    &AuditRecord {
                        action: "world.assign",
                        target: Some(&target),
                        note: Some(&note),
                        ..AuditRecord::default()
                    },
                )?;
                Ok(())
            })
            .await;
        if let Err(error) = written {
            error!(
                code = error.code,
                "the audit row of a world assignment could not be written"
            );
        }
        to_result(&trove_admin::results::WorldAssignment {
            account: admin_account(account),
            world: summary,
        })
    }
}

impl Backend {
    /// `world.tp`: `account`'s player, in a world, goes to the world named: within its own world
    /// a `TeleportTo` the point (its spawn without one), to another a world change
    /// ([`crate::travel`]) after which it stands at the point. Audited as `world.tp` naming the
    /// account and the world by their local ids.
    async fn world_tp(
        &self,
        actor: Actor,
        params: trove_admin::WorldTpParams,
    ) -> Result<Value, AdminError> {
        let (account, world) = self
            .store(move |store| {
                let account = resolve_account(store, &params.account)?;
                Ok((account, resolve_world(store, &params.world)?))
            })
            .await?;
        let instance = self
            .shared
            .worlds
            .all()
            .into_iter()
            .find(|instance| instance.world.id == world.id)
            .ok_or_else(|| {
                AdminError::invalid_state(format!(
                    "world #{} {:?} is not served",
                    world.id, world.name
                ))
            })?;
        let session = self.shared.registry.in_world(account).ok_or_else(|| {
            AdminError::invalid_state(format!("account #{} is not in a world", account.0))
        })?;
        let position = params.position;
        let changed = session.assignment().world != world.id;
        if changed {
            session.set_arrival(position);
            if let Err(code) = crate::travel::change_world(
                &self.shared,
                &session,
                crate::travel::Destination::World(world.id),
            )
            .await
            {
                session.set_arrival(None);
                return Err(AdminError::invalid_state(format!(
                    "the world change was refused (NM_WORLD_INFO code {code})"
                )));
            }
        } else {
            let at = position.unwrap_or_else(|| {
                let [x, y, z] = instance.spawn.map(|v| v as f32);
                [x + 0.5, y, z + 0.5]
            });
            let told = self
                .world(move |_, host| Ok(host.teleport(account, at)))
                .await?;
            if !told {
                return Err(AdminError::invalid_state(format!(
                    "account #{} is not in a world",
                    account.0
                )));
            }
        }
        let note = format!("world:{}", world.id.0);
        let written = self
            .store(move |store| {
                let target = format!("account:{}", account.0);
                store.audit().record(
                    actor,
                    &AuditRecord {
                        action: "world.tp",
                        target: Some(&target),
                        note: Some(&note),
                        ..AuditRecord::default()
                    },
                )?;
                Ok(())
            })
            .await;
        if let Err(error) = written {
            error!(
                code = error.code,
                "the audit row of a world.tp could not be written"
            );
        }
        let id = world.id;
        let areas = self
            .store(move |store| Ok(store.worlds().protected_areas(id)?.len()))
            .await?;
        let summary = world_summary(&world, areas, 0)
            .ok_or_else(|| AdminError::internal("unexpected world kind"))?;
        to_result(&trove_admin::results::WorldTravel {
            account: admin_account(account),
            world: summary,
            position,
            changed,
        })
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

#[cfg(test)]
mod tests {
    use trove_admin::MobName;
    use trove_admin::PuppetAction as Admin;

    use super::*;
    use crate::world::puppets::SeenMob as Seen;

    #[test]
    fn puppet_errors_map_to_admin_codes() {
        let missing = puppet_error(PuppetError::NotFound(7));
        assert_eq!(missing.code, AdminError::NOT_FOUND);
        assert_eq!(missing.message, "no puppet 7");
        let refused = puppet_error(PuppetError::Refused("account #3 is in a world".to_owned()));
        assert_eq!(refused.code, AdminError::INVALID_STATE);
        assert_eq!(refused.message, "account #3 is in a world");
        let gone = puppet_error(PuppetError::Gone);
        assert_eq!(gone.code, AdminError::INTERNAL);
        assert_eq!(gone.message, "troved is shutting down");
    }

    #[test]
    fn puppet_actions_carry_over_with_the_same_names() {
        for (admin, ours) in [
            (
                Admin::Goto {
                    x: 1.0,
                    y: 2.0,
                    z: -3.0,
                },
                PuppetAction::Goto {
                    to: [1.0, 2.0, -3.0],
                },
            ),
            (
                Admin::Teleport {
                    x: -1.5,
                    y: 64.0,
                    z: 0.0,
                },
                PuppetAction::Teleport {
                    to: [-1.5, 64.0, 0.0],
                },
            ),
            (
                Admin::Face { yaw_degrees: 90.0 },
                PuppetAction::Face { yaw_degrees: 90.0 },
            ),
            (Admin::Stop, PuppetAction::Stop),
            (
                Admin::Attack { seconds: 3.0 },
                PuppetAction::Attack { seconds: 3.0 },
            ),
            (Admin::Ability, PuppetAction::Ability),
            (Admin::Shoot, PuppetAction::Shoot),
            (Admin::Fight, PuppetAction::Fight),
            (
                Admin::Follow {
                    entity: trove_admin::EntityRef::Id(70_001),
                },
                PuppetAction::Follow {
                    target: FollowTarget::Entity(70_001),
                },
            ),
            (
                Admin::Follow {
                    entity: trove_admin::EntityRef::Name(
                        trove_admin::DisplayName::new("Rick").unwrap(),
                    ),
                },
                PuppetAction::Follow {
                    target: FollowTarget::Player("Rick".to_owned()),
                },
            ),
            (
                Admin::Spawn {
                    mob: MobName::new("tortoise_small").unwrap(),
                    count: 5,
                },
                PuppetAction::Spawn {
                    mob: "tortoise_small".to_owned(),
                    count: 5,
                },
            ),
            (Admin::Despawn, PuppetAction::Despawn),
            (
                Admin::Say {
                    text: trove_admin::ChatText::new("hi").unwrap(),
                    channel: trove_admin::ChatChannel::World,
                },
                PuppetAction::Say {
                    text: "hi".to_owned(),
                    world: true,
                },
            ),
            (Admin::Jump, PuppetAction::Jump),
            (
                Admin::Emote {
                    emote: trove_admin::Emote::Bow,
                },
                PuppetAction::Emote { emote: 10 },
            ),
            (
                Admin::Class {
                    class: trove_admin::ClassName::new("knight").unwrap(),
                },
                PuppetAction::Class {
                    class: "knight".to_owned(),
                },
            ),
            (
                Admin::Wander { radius: 4.0 },
                PuppetAction::Wander { radius: 4.0 },
            ),
        ] {
            let name = admin.name();
            assert_eq!(ours.to_string(), name);
            assert_eq!(puppet_action(admin), Ok(ours), "{name}");
        }
        // A move to another world is the board's: the world comes back.
        let world = WorldRef::Name("novice".parse().unwrap());
        assert_eq!(
            puppet_action(Admin::World {
                world: world.clone()
            }),
            Err(world)
        );
        // Every emote the API names has the client's number.
        for emote in trove_admin::Emote::ALL {
            assert_ne!(
                puppet_action(Admin::Emote { emote }),
                Ok(PuppetAction::Emote { emote: 0 }),
                "{emote}"
            );
        }
    }

    #[test]
    fn puppet_reports_become_statuses() {
        let report = PuppetReport {
            id: 2,
            account: AccountId(3),
            entity: 70_001,
            world: WorldId(1),
            visible: false,
            position: [10.5, 64.0, -3.25],
            yaw_degrees: 90.0,
            mode: "fighting",
            health_percent: Some(87.5),
            hits_dealt: 12,
            damage_dealt: 340,
            kills: 2,
            hits_taken: 5,
            mobs: vec![Seen {
                entity: 4_242,
                asset_path: None,
                position: [12.0, 64.0, -3.0],
                distance: 1.5,
                health: Some(120),
                dying: true,
            }],
            received: vec![
                ("EntityUpdate".to_owned(), 420),
                ("SetHealthLocal".to_owned(), 7),
            ],
            note: Some("hit #4242".to_owned()),
        };
        let status = puppet_status(&report);
        assert_eq!(
            (status.id, status.account, status.world, status.entity),
            (
                2,
                trove_admin::AccountId(3),
                trove_admin::WorldId(1),
                70_001
            )
        );
        assert_eq!(status.mode, "fighting");
        assert_eq!(status.position, [10.5, 64.0, -3.25]);
        assert_eq!(
            (
                status.hits_dealt,
                status.damage_dealt,
                status.kills,
                status.hits_taken
            ),
            (12, 340, 2, 5)
        );
        assert_eq!(status.mobs.len(), 1);
        assert_eq!(status.mobs[0].health, Some(120));
        assert!(status.mobs[0].dying);
        assert_eq!(
            status.received,
            [
                MessageCount {
                    name: "EntityUpdate".to_owned(),
                    count: 420
                },
                MessageCount {
                    name: "SetHealthLocal".to_owned(),
                    count: 7
                },
            ]
        );
        assert_eq!(status.note.as_deref(), Some("hit #4242"));
        assert_eq!(puppet_audit_note(&report), "account:3 world:1");
        let visible = PuppetReport {
            visible: true,
            ..report
        };
        assert_eq!(puppet_audit_note(&visible), "account:3 world:1 visible");
    }
}

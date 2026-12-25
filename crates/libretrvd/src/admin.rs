//! The admin endpoint's backend: every `libretrv-admin` method over the store, the world host,
//! the session registry and the pending-login list.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::SystemTime;

use libretrv_admin::results::{
    AccountLabel, AccountSummary, ApplyReport, AuditEntry, ClaimListed, ClassProgress,
    ClassProgressReport, CollectionKindHeld, CollectionListReport, CollectionReport,
    CornerstoneImported, GardenAged, GardenCount, GardenReport, HeldCollectable, HeldItem,
    ImportStatus, InventoryReport, ItemMatch, ItemMatches, ListingCancelled, ListingReport,
    MadeItem, MasteryProgress, MasteryReport, NetBudget, NetBytes, NetPlayer, NetReport,
    ProfileResetReport, ProtectedArea, PuppetStatus, ServerStatus, SessionInfo, SkillSet,
    TableChanges, WorldProtectionReport, WorldPvpReport, WorldResetReport, WorldSummary,
};
use libretrv_admin::types::mask_identifier;
use libretrv_admin::{
    AccountRef, AdminBackend, AdminError, CollectionKindName, ContainerName, ItemSearchKind,
    ListingStateName, Request, Timestamp, WorldRef, to_result,
};
use libretrv_content::tables::{PLAYER_METRICS, item_rarity, item_type, player_metric, profession};
use libretrv_store::market::{ListFilter, Listing, ListingState, MarketError};
use libretrv_store::{
    Account, AccountId, Actor, ApplyMode, ApplyOptions, AuditRecord, ErrorClass, ImportState,
    ProfileTable, SanctionKind, Store, StoreError, World, WorldId, WorldKind,
};
use libretrv_world::cornerstone_file::{CornerstoneFile, FORMAT as CORNERSTONE_FORMAT};
use libretrv_world::finder::ItemKind;
use libretrv_world::inventory::{ContainerKind, InventoryRefusal};
use libretrv_world::progress::{Progress, ProgressChange};
use libretrv_world::worlds::ZoneLevel;
use libretrv_world::{GrantError, HeldChange, ItemStack, WorldError};
use serde_json::Value;
use tracing::{error, info};

use crate::server::Shared;
use crate::store_actor::WorldHandle;
use crate::token::fill_random;
use crate::world::host::{
    AdHoc, ChallengeRefusal, DRAGONS, DailySet, Gift, GiftRefusal, GoldenThreadChange, MasteryMade,
    ProgressMade, ProgressRefusal, PvpRefusal, SOULS_ROW, TomeSet, WorldHost, row_name,
};
use crate::world::puppets::{PuppetError, PuppetSpec};
use crate::world_threads::SEAT_WAIT;

mod auth;
mod grants;
mod moderation;
mod operations;
mod renames;

/// How many matches `item.search` returns when it is not told (`libretrv_admin::ITEM_SEARCH_MAX`
/// at most).
const ITEM_SEARCH_LIMIT: u32 = 50;

/// An account-scoped arm's result: the report `body` makes about account `id` (with `account` its
/// label), run where [`Backend::for_account`] runs it. A macro, so that the job's closure stays
/// in its arm and keeps its job label in `server.metrics` (`crate::store_actor`).
macro_rules! account_report {
    ($backend:expr, $id:ident, |$store:ident, $host:tt, $account:ident| $body:block) => {{
        let report = $backend
            .for_account($id, move |$store, $host| {
                let $account = label(&existing($store, $id)?);
                $body
            })
            .await?;
        to_result(&report)
    }};
}

/// trvd's [`AdminBackend`].
pub(crate) struct Backend {
    shared: Arc<Shared>,
    /// The account whose chat line runs the method (`crate::chat_moderation`), named as a
    /// note's author.
    typed_by: Option<AccountId>,
}

impl Backend {
    pub(crate) fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            typed_by: None,
        }
    }

    /// The backend of `account`'s moderation lines in chat.
    pub(crate) fn for_chat(shared: Arc<Shared>, account: AccountId) -> Self {
        Self {
            shared,
            typed_by: Some(account),
        }
    }

    /// Who a note `actor` writes is by: `uid 1000` on the admin socket, `account 3` in chat.
    fn author(&self, actor: Actor) -> String {
        match (actor, self.typed_by) {
            (Actor::Admin { uid, .. }, _) => format!("uid {uid}"),
            (Actor::Server { .. }, Some(account)) => format!("account {}", account.0),
            (Actor::Server { .. }, None) => "server".to_owned(),
        }
    }

    /// The live club `club` names, by id or name (`crate::clubs::find`).
    fn club(&self, club: &str) -> Result<libretrv_world::clubs::ClubId, AdminError> {
        crate::clubs::find(&self.shared, club).ok_or_else(|| no_club(club))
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

    /// Runs `job` on `host`, with the store it writes.
    async fn run_on<T, F>(host: WorldHandle, job: F) -> Result<T, AdminError>
    where
        F: FnOnce(&mut Store, &mut WorldHost) -> Result<T, JobError> + Send + 'static,
        T: Send + 'static,
    {
        host.call_world(job)
            .await
            .map_err(|gone| AdminError::internal(gone.to_string()))?
            .map_err(JobError::into_admin)
    }

    /// Runs `job` on the store thread's host: for what needs the worlds' content alone
    /// (`crate::world_threads`).
    async fn world<T, F>(&self, job: F) -> Result<T, AdminError>
    where
        F: FnOnce(&mut Store, &mut WorldHost) -> Result<T, JobError> + Send + 'static,
        T: Send + 'static,
    {
        Self::run_on(self.shared.store.clone().into(), job).await
    }

    /// Runs `job` on the thread of the world `target` names: the one serving it, else the one
    /// serving it now when trvd serves it on demand, a club's world or one stopped idle
    /// ([`crate::travel::serve_named`]), else the store thread's host.
    async fn on_world<T, F>(&self, target: WorldRef, job: F) -> Result<T, AdminError>
    where
        F: FnOnce(&mut Store, &mut WorldHost) -> Result<T, JobError> + Send + 'static,
        T: Send + 'static,
    {
        let world = self
            .store(move |store| resolve_world(store, &target))
            .await?;
        let _changing = self.shared.worlds.idle_lock().read().await;
        let host = match self.served_for(&world).await? {
            Some(instance) => instance.host.clone(),
            None => self.shared.store.clone().into(),
        };
        Self::run_on(host, job).await
    }

    /// Runs `job` on the thread of the world `target` names while it is served, else on the
    /// store thread's host, without serving it: for what reads the world's rows alone.
    async fn on_world_rows<T, F>(&self, target: WorldRef, job: F) -> Result<T, AdminError>
    where
        F: FnOnce(&mut Store, &mut WorldHost) -> Result<T, JobError> + Send + 'static,
        T: Send + 'static,
    {
        let world = self
            .store(move |store| Ok(resolve_world(store, &target)?.id))
            .await?;
        Self::run_on(self.host_of_world(world), job).await
    }

    /// Why trvd does not serve `world` for an admin's command that names it: not served now and
    /// served on demand neither as a club's world nor as one stopped idle, or stopped idle and
    /// expired since ([`crate::travel::serve_named`]). `None` when it is served or will be.
    fn unserved(&self, world: &World) -> Option<String> {
        if self.shared.worlds.get(world.id).is_some() {
            return None;
        }
        if let Some(expired) = self.stopped_and_expired(world) {
            return Some(expired);
        }
        let stopped = self.shared.worlds.stopped(world.id);
        let club = self.shared.clubs.read().club_of_world(world.id).is_some();
        (!stopped && !club).then(|| format!("world #{} {:?} is not served", world.id, world.name))
    }

    /// Why `world`, stopped idle, is not served again: it has expired since. `None` for any
    /// other world.
    fn stopped_and_expired(&self, world: &World) -> Option<String> {
        let now = crate::travel::unix_now();
        let expired = || libretrv_world::world_expired(world, self.shared.world_lifetime, now);
        (self.shared.worlds.stopped(world.id) && expired()).then(|| {
            format!(
                "world #{} {:?} stopped idle and has expired; its tier's next visit makes a fresh \
                 world",
                world.id, world.name
            )
        })
    }

    /// The instance serving `world` for an admin's command, served now when trvd serves it on
    /// demand ([`crate::travel::serve_named`]); `None` for a world it does not serve
    /// ([`Backend::unserved`]).
    async fn served_for(
        &self,
        world: &World,
    ) -> Result<Option<Arc<crate::world::Instance>>, AdminError> {
        if let Some(expired) = self.stopped_and_expired(world) {
            return Err(AdminError::invalid_state(expired));
        }
        if self.unserved(world).is_some() {
            return Ok(None);
        }
        crate::travel::serve_named(&self.shared, world.id)
            .await
            .map_err(|code| {
                AdminError::invalid_state(format!(
                    "world #{} {:?} cannot be served again (NM_WORLD_INFO code {code}); see \
                     trvd's log",
                    world.id, world.name
                ))
            })
    }

    /// Runs `job` on each world thread's host while worlds have threads of their own; the store
    /// thread's host is the caller's to run.
    async fn on_world_threads<F>(&self, job: F) -> Result<(), AdminError>
    where
        F: Fn(&mut Store, &mut WorldHost) + Clone + Send + 'static,
    {
        if self.shared.threads.threaded() {
            for host in self.shared.worlds.hosts() {
                let job = job.clone();
                Self::run_on(host, move |store, host| {
                    job(store, host);
                    Ok(())
                })
                .await?;
            }
        }
        Ok(())
    }

    /// Every host: the store thread's, and each world thread's while worlds have threads.
    fn all_hosts(&self) -> Vec<WorldHandle> {
        let mut hosts: Vec<WorldHandle> = vec![self.shared.store.clone().into()];
        if self.shared.threads.threaded() {
            hosts.extend(self.shared.worlds.hosts());
        }
        hosts
    }

    /// `gear.restat` (`libretrv_world::gear::restat`): a dry run reads the store as it is. A run
    /// is refused while any player or puppet is in a world, whose items live in memory. It
    /// writes every host's unsaved state first, then reads each host's chests again.
    async fn restat_gear(
        &self,
        actor: Actor,
        apply: bool,
    ) -> Result<libretrv_admin::results::GearRestatReport, AdminError> {
        if apply {
            let mut playing = 0;
            for host in self.all_hosts() {
                let count = |_: &mut Store, host: &mut WorldHost| {
                    let instances = host.registry().instances();
                    Ok(instances
                        .map(|world| world.players().count())
                        .sum::<usize>())
                };
                playing += Self::run_on(host, count).await?;
            }
            if playing > 0 {
                return Err(AdminError::invalid_state(format!(
                    "{playing} players are in worlds; restat gear when no one plays"
                )));
            }
            for host in self.all_hosts() {
                Self::run_on(host, |store, host| Ok(host.flush_all(store)?)).await?;
            }
        }
        let pieces = self
            .world(move |store, host| {
                let content = std::sync::Arc::clone(host.registry().content());
                let tuning = &content.data.tuning().gear;
                let with = (&*content.items, &content.gem_tiers, tuning);
                Ok(libretrv_world::gear::restat::restat_stored(
                    store, with, actor, apply,
                )?)
            })
            .await?;
        if apply {
            for host in self.all_hosts() {
                let reload =
                    |store: &mut Store, host: &mut WorldHost| Ok(host.reload_chests(store)?);
                Self::run_on(host, reload).await?;
            }
            info!(%actor, pieces = pieces.len(), "stored gear restatted");
        }
        Ok(libretrv_admin::results::GearRestatReport {
            applied: apply,
            pieces: pieces.into_iter().map(restatted_piece).collect(),
        })
    }

    /// The thread of the served world `world`, else the store thread's host.
    fn host_of_world(&self, world: WorldId) -> WorldHandle {
        self.shared.worlds.get(world).map_or_else(
            || self.shared.store.clone().into(),
            |instance| instance.host.clone(),
        )
    }

    /// Runs `job` about account `id`. While its player is in a world it runs on that world's
    /// thread. Else it runs on the store thread's host with the account's seat taken, so that
    /// no join of it reads what the job writes before it is written (`crate::world_threads`).
    async fn for_account<T, F>(&self, id: AccountId, job: F) -> Result<T, AdminError>
    where
        F: FnOnce(&mut Store, &mut WorldHost) -> Result<T, JobError> + Send + 'static,
        T: Send + 'static,
    {
        if let Some((_, instance)) = self.shared.worlds.of_account(id) {
            return Self::run_on(instance.host.clone(), job).await;
        }
        if !self.shared.threads.threaded() {
            return self.world(job).await;
        }
        let seat = self.shared.worlds.seats.take(id, SEAT_WAIT).await;
        match (seat, self.shared.worlds.of_account(id)) {
            (Some(seat), _) => {
                let done = self.world(job).await;
                drop(seat);
                done
            }
            // It entered a world meanwhile.
            (None, Some((_, instance))) => Self::run_on(instance.host.clone(), job).await,
            (None, None) => Err(AdminError::invalid_state(format!(
                "account {id} is between worlds; try again"
            ))),
        }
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
        made: Option<MadeItem>,
    ) -> Result<Value, AdminError> {
        let report = self
            .for_account(id, move |store, host| {
                let account = existing(store, id)?;
                let change = host.grant_items(store, actor, action, id, &[stack], &note)?;
                Ok(InventoryReport {
                    made,
                    ..changed_report(&account, &change)
                })
            })
            .await?;
        to_result(&report)
    }

    /// `change` of the progress of account `id`'s player in `class`, its active class without
    /// one (`xp.grant`, `level.set`; [`WorldHost::change_progress`]), audited as `action`.
    async fn change_progress(
        &self,
        actor: Actor,
        action: &'static str,
        id: AccountId,
        class: Option<String>,
        change: ProgressChange,
    ) -> Result<Value, AdminError> {
        let report = self
            .for_account(id, move |store, host| {
                let account = existing(store, id)?;
                let made =
                    host.change_progress(store, actor, action, id, class.as_deref(), change)?;
                Ok(progress_report(&account, &made))
            })
            .await?;
        to_result(&report)
    }

    /// `change` of the mastery of `track` of account `id`'s player (`mastery.grant`,
    /// `mastery.set`; [`WorldHost::change_mastery`]), audited as `action`.
    async fn change_mastery(
        &self,
        actor: Actor,
        (action, track): (&'static str, libretrv_admin::MasteryTrackName),
        id: AccountId,
        change: ProgressChange,
    ) -> Result<Value, AdminError> {
        let track = match track {
            libretrv_admin::MasteryTrackName::Trv => libretrv_world::progress::Track::Trv,
            libretrv_admin::MasteryTrackName::Geode => libretrv_world::progress::Track::Geode,
            libretrv_admin::MasteryTrackName::Battle => libretrv_world::progress::Track::Pvp,
        };
        let report = self
            .for_account(id, move |store, host| {
                let account = existing(store, id)?;
                let made = host.change_mastery(store, actor, (action, track), id, change)?;
                Ok(mastery_report(&account, &made))
            })
            .await?;
        to_result(&report)
    }

    /// `collection.grant` (`grant`) or `collection.remove` ([`WorldHost::change_collections`];
    /// of recipes, a prefab under `recipes/` or the kind, [`WorldHost::change_recipes`]).
    async fn change_collections(
        &self,
        actor: Actor,
        params: libretrv_admin::CollectionParams,
        grant: bool,
    ) -> Result<Value, AdminError> {
        let id = self.account_id(params.account).await?;
        let key = params.prefab.map(|prefab| prefab.as_str().to_owned());
        let recipes = match params.kind {
            Some(kind) => kind == CollectionKindName::Recipe,
            None => key
                .as_deref()
                .is_some_and(|key| key.starts_with("recipes/")),
        };
        let kind = params.kind.map(CollectionKindName::kind);
        let report = self
            .for_account(id, move |store, host| {
                let account = existing(store, id)?;
                let made = if recipes {
                    let keys = host
                        .recipes_named(key.as_deref())
                        .map_err(JobError::Refused)?;
                    host.change_recipes(store, actor, id, &keys, grant)?
                } else {
                    let keys = host
                        .collectables_named(key.as_deref(), kind, grant)
                        .map_err(JobError::Refused)?;
                    host.change_collections(store, actor, id, &keys, grant)?
                };
                Ok(CollectionReport {
                    account: label(&account),
                    online: made.online,
                    changed: made.changed,
                    power_rank: made.power_rank,
                    light: made.light,
                })
            })
            .await?;
        to_result(&report)
    }

    /// Gives what a gear or gem grant made, as [`Backend::grant`] gives it.
    async fn grant_made(
        &self,
        actor: Actor,
        action: &'static str,
        id: AccountId,
        made: grants::Made,
    ) -> Result<Value, AdminError> {
        self.grant(actor, action, id, made.stack, made.note, Some(made.made))
            .await
    }
}

/// The report of a class's progress changed ([`Backend::change_progress`]).
fn progress_report(account: &Account, made: &ProgressMade) -> ClassProgressReport {
    let shown = |progress: Progress| {
        let needed = Progress::needed(progress.level);
        ClassProgress {
            level: progress.level,
            xp: progress.xp,
            needed,
            paragon: progress.paragon,
            paragon_needed: needed
                .is_none()
                .then_some(libretrv_world::progress::PARAGON_XP),
        }
    };
    ClassProgressReport {
        account: label(account),
        online: made.online,
        class: made.class.clone(),
        active: made.active,
        before: shown(made.before),
        after: shown(made.after),
        gained: made.gained,
    }
}

/// The report of a mastery changed ([`Backend::change_mastery`]).
fn mastery_report(account: &Account, made: &MasteryMade) -> MasteryReport {
    MasteryReport {
        account: label(account),
        online: made.online,
        before: MasteryProgress {
            level: made.before.level,
            xp: made.before.xp,
            needed: made.needed_before,
        },
        after: MasteryProgress {
            level: made.after.level,
            xp: made.after.xp,
            needed: made.needed,
        },
        gained: made.gained,
        power_rank: made.power_rank,
        max_level: made.max_level,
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
        made: None,
    }
}

/// What a store job of an admin request can fail with.
enum JobError {
    Store(StoreError),
    /// libretrv-world refused or failed.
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
    /// The game's rules refuse what a grant gives: why.
    Refused(String),
    /// `xp.grant` or `level.set` names a class the game lacks.
    NoClassNamed(String),
}

impl From<ProgressRefusal> for JobError {
    fn from(error: ProgressRefusal) -> Self {
        match error {
            ProgressRefusal::UnknownClass(name) => Self::NoClassNamed(name),
            ProgressRefusal::World(error) => error.into(),
            ProgressRefusal::Store(error) => error.into(),
        }
    }
}

impl From<ChallengeRefusal> for JobError {
    fn from(refusal: ChallengeRefusal) -> Self {
        Self::Refused(refusal.to_string())
    }
}

impl From<crate::world::host::SubclassRefused> for JobError {
    fn from(error: crate::world::host::SubclassRefused) -> Self {
        use crate::world::host::SubclassRefused;
        match error {
            SubclassRefused::UnknownName(name) => Self::NoClassNamed(name),
            SubclassRefused::Store(error) => error.into(),
            refused => Self::Refused(refused.to_string()),
        }
    }
}

impl From<crate::world::host::ProgressionRefused> for JobError {
    fn from(error: crate::world::host::ProgressionRefused) -> Self {
        use crate::world::host::ProgressionRefused;
        match error {
            ProgressionRefused::Store(error) => error.into(),
            refused => Self::Refused(refused.to_string()),
        }
    }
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

impl From<GiftRefusal> for JobError {
    fn from(refusal: GiftRefusal) -> Self {
        match refusal {
            GiftRefusal::Store(error) => Self::Store(error),
            GiftRefusal::NoItem => Self::Items(InventoryRefusal::UnknownItem),
            refusal => Self::Refused(refusal.to_string()),
        }
    }
}

/// An admin's ad-hoc claim of `items`, its text the `$AdHocClaim_` one of `text` (`default` when
/// none is asked), one of [`crate::protocol::GIFT_TEXTS`]: `claims.grant`, `claims.grant_all` and
/// `redeem.create`.
fn adhoc_gift(
    items: Vec<(String, u32)>,
    text: Option<&str>,
    default: &str,
) -> Result<AdHoc, AdminError> {
    let text = text.unwrap_or(default);
    if !crate::protocol::GIFT_TEXTS.contains(&text) {
        let texts = crate::protocol::GIFT_TEXTS.join(", ");
        return Err(AdminError::invalid_params(format!(
            "text must be one of {texts}"
        )));
    }
    Ok(AdHoc {
        items,
        text: format!("$AdHocClaim_{text}"),
    })
}

/// The profession `name` names, case and underscores aside, and the game's name for it
/// (`KProfession`).
fn profession_named(name: &str) -> Option<(i64, &'static str)> {
    let fold = |text: &str| text.replace('_', "").to_ascii_lowercase();
    let named = |(value, exe): &&(i64, &str)| *value >= 0 && fold(exe) == fold(name);
    profession::ALL.iter().find(named).copied()
}

impl From<WorldError> for JobError {
    fn from(error: WorldError) -> Self {
        match error {
            WorldError::Store(error) => Self::Store(error),
            other => Self::World(other),
        }
    }
}

/// Why an admin's `store.grant` gave nothing, for its error.
fn store_refusal(refusal: crate::world::content::PurchaseRefusal) -> String {
    match refusal {
        crate::world::content::PurchaseRefusal::AlreadyOwn => {
            "the account owns all the product gives, or its buy-once key".into()
        }
        _ => "what the product gives does not fit the player's bags or the top of its credits, or \
              the store failed"
            .into(),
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
                InventoryRefusal::NoContainer => AdminError::invalid_params(
                    "no container of the player holds that item (a collectable or an ability \
                     goes to the collections, not to a bag)",
                ),
                InventoryRefusal::InvalidSlot => {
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
            Self::Refused(why) => AdminError::invalid_params(why),
            Self::NoClassNamed(name) => {
                AdminError::not_found(format!("the game has no class named {name:?}"))
            }
        }
    }
}

/// A seed for a grant's rolls (`libretrv_world::gear::make`, `libretrv_world::gems::make`) or an
/// upgrade's: the clock's nanoseconds, so that each rolls its own values.
pub(crate) fn roll_seed() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_nanos() & u128::from(u64::MAX)).unwrap_or(0)
        })
}

/// The audit actor for an admin peer.
fn actor(peer: libretrv_admin::Actor) -> Actor {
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
        StoreError::Market(MarketError::NotFound) => {
            AdminError::not_found("no listing has that id")
        }
        StoreError::Market(MarketError::WrongState | MarketError::Taken) => {
            AdminError::invalid_state("the listing is not open: it was sold or cancelled already")
        }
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
        other => refusal(other.class(), &other).unwrap_or_else(|| {
            error!(error = %other, "store failure during an admin request");
            AdminError::internal("the store failed; see trvd's log")
        }),
    }
}

/// Maps a libretrv-world error to an admin error. Its messages name local ids only.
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
            "world #{world} is a {kind} world, which trvd does not run"
        )),
        WorldError::WorldBusy { world, players } => AdminError::invalid_state(format!(
            "world #{world} still has {players} player(s); move them out first (world tp)"
        )),
        other => refusal(other.class(), &other).unwrap_or_else(|| {
            error!(error = %other, "world failure during an admin request");
            AdminError::internal("the world failed; see trvd's log")
        }),
    }
}

/// The answer to an error that is a refusal, not a failure of trvd ([`ErrorClass`]): the
/// asker is told why, in the error's own words (which name local ids only), and trvd's log
/// holds nothing of it. `None` for a failure, which the caller logs.
fn refusal(class: ErrorClass, error: &dyn std::fmt::Display) -> Option<AdminError> {
    let message = error.to_string();
    match class {
        ErrorClass::NotFound => Some(AdminError::not_found(message)),
        ErrorClass::Invalid => Some(AdminError::invalid_params(message)),
        ErrorClass::Refused => Some(AdminError::invalid_state(message)),
        ErrorClass::AdminOnly => Some(AdminError::forbidden(message)),
        ErrorClass::Failure => None,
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

fn local_account(id: libretrv_admin::AccountId) -> AccountId {
    AccountId(i64::try_from(id.0).unwrap_or(i64::MAX))
}

pub(crate) fn admin_account(id: AccountId) -> libretrv_admin::AccountId {
    libretrv_admin::AccountId(u64::try_from(id.0).unwrap_or(0))
}

fn timestamp(at: time::OffsetDateTime) -> Timestamp {
    Timestamp::from_system_time(SystemTime::from(at)).unwrap_or_else(Timestamp::now)
}

fn import_state(state: ImportState) -> libretrv_admin::ImportState {
    match state {
        ImportState::Never => libretrv_admin::ImportState::Never,
        ImportState::Armed => libretrv_admin::ImportState::Armed,
        ImportState::Staged(_) => libretrv_admin::ImportState::Staged,
        ImportState::Imported => libretrv_admin::ImportState::Imported,
    }
}

/// The store's counter rows `metrics`, by name (`tally::row_name`).
fn metrics_named(metrics: Vec<(i64, i64)>) -> BTreeMap<String, i64> {
    let named = metrics
        .into_iter()
        .map(|(metric, value)| (row_name(metric), value));
    named.collect()
}

/// `boards.show`'s and `boards.clear`'s report of `board`'s `rows` in its period ending at `ends`.
fn board_report(
    (board, ends): (i64, i64),
    removed: Option<u64>,
    rows: Vec<crate::protocol::BoardRow>,
) -> libretrv_admin::results::BoardReport {
    let rows = rows
        .into_iter()
        .map(|row| libretrv_admin::results::BoardListed {
            rank: row.rank,
            account: AccountLabel {
                id: admin_account(AccountId(row.id)),
                label: Some(row.name),
            },
            score: row.score,
        });
    libretrv_admin::results::BoardReport {
        board,
        period_ends: ends,
        removed,
        rows: rows.collect(),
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
        login: None,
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

/// libretrv-admin's name of `kind`; `None` for the cornerstone and club kinds, which it has no name
/// for yet.
pub(crate) fn admin_kind(kind: WorldKind) -> Option<libretrv_admin::WorldKind> {
    match kind {
        WorldKind::Hub => Some(libretrv_admin::WorldKind::Hub),
        WorldKind::Adventure => Some(libretrv_admin::WorldKind::Adventure),
        // A coin game's world is made for one game as a run's is, a delve's for one delve.
        WorldKind::Run | WorldKind::Minigame | WorldKind::Delve => {
            Some(libretrv_admin::WorldKind::Run)
        }
        WorldKind::TowerLobby => Some(libretrv_admin::WorldKind::TowerLobby),
        WorldKind::Club | WorldKind::VaultClub => Some(libretrv_admin::WorldKind::Club),
        WorldKind::SkyRealm => Some(libretrv_admin::WorldKind::SkyRealm),
        WorldKind::GeodeHub => Some(libretrv_admin::WorldKind::GeodeHub),
        WorldKind::Tutorial => Some(libretrv_admin::WorldKind::Tutorial),
        WorldKind::GeodeCave => Some(libretrv_admin::WorldKind::GeodeCave),
        // libretrv-admin has no cornerstone kind yet, and trvd never creates such worlds.
        WorldKind::Cornerstone => None,
    }
}

/// The store's kind of `kind` (`world.create` refuses the kinds trvd makes alone).
fn store_kind(kind: libretrv_admin::WorldKind) -> WorldKind {
    match kind {
        libretrv_admin::WorldKind::Hub => WorldKind::Hub,
        libretrv_admin::WorldKind::Adventure => WorldKind::Adventure,
        libretrv_admin::WorldKind::Run => WorldKind::Run,
        libretrv_admin::WorldKind::TowerLobby => WorldKind::TowerLobby,
        libretrv_admin::WorldKind::Club => WorldKind::Club,
        libretrv_admin::WorldKind::SkyRealm => WorldKind::SkyRealm,
        libretrv_admin::WorldKind::GeodeHub => WorldKind::GeodeHub,
        libretrv_admin::WorldKind::Tutorial => WorldKind::Tutorial,
        libretrv_admin::WorldKind::GeodeCave => WorldKind::GeodeCave,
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

fn area(area: &libretrv_store::ProtectedArea) -> Result<ProtectedArea, AdminError> {
    let aabb = libretrv_admin::Aabb::new(area.bounds.min(), area.bounds.max())
        .map_err(|invalid| AdminError::internal(invalid.message().to_owned()))?;
    Ok(ProtectedArea {
        id: libretrv_admin::AreaId(u64::try_from(area.id.0).unwrap_or(0)),
        world_id: libretrv_admin::WorldId(u64::try_from(area.world_id.0).unwrap_or(0)),
        aabb,
        label: area.label.clone(),
        created_at: timestamp(area.created_at),
    })
}

/// A failed `mob.spawn` or `mob.titan` of `mob` beside account `id`'s player as an admin error.
fn spawn_failure(id: AccountId, mob: &str, failure: crate::chat::SpawnFailure) -> AdminError {
    use crate::chat::SpawnFailure;
    match failure {
        SpawnFailure::NoPrefabs => AdminError::invalid_state(
            "no mobs can be spawned: trvd runs without the install's mob prefabs",
        ),
        SpawnFailure::Unusable(reason) => {
            AdminError::invalid_state(format!("{mob} cannot be spawned: {reason}"))
        }
        SpawnFailure::Refused(refusal) => object_refusal(id, refusal),
        SpawnFailure::ShuttingDown => AdminError::internal("trvd is shutting down"),
    }
}

/// The error of an admin request for account `id`'s player when it is in no world.
fn not_in_world(id: AccountId) -> AdminError {
    AdminError::invalid_state(format!("account #{} is not in a world", id.0))
}

/// A refused `mob.spawn`, `mob.titan` or `mob.despawn` as an admin error.
fn object_refusal(id: AccountId, refusal: crate::world::host::ObjectRefusal) -> AdminError {
    use crate::world::host::ObjectRefusal;
    match refusal {
        ObjectRefusal::NotInWorld => not_in_world(id),
        ObjectRefusal::Full { held } => AdminError::invalid_state(format!(
            "the world holds {held} spawned mobs, the most it keeps; mob.despawn first"
        )),
        ObjectRefusal::Unspawnable { mob } => AdminError::invalid_state(format!(
            "{mob} cannot be spawned: its prefab cannot be used"
        )),
        refusal @ ObjectRefusal::NoTitan { .. } => AdminError::invalid_state(refusal.to_string()),
    }
}

/// The wall clock's Unix milliseconds, as the Marketplace's times are kept.
fn wall_ms() -> i64 {
    let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    since.map_or(0, |since| {
        i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
    })
}

/// `listing` as `market.list` shows it at `now`, Unix milliseconds: no names, the seller by its
/// local id.
fn listing_report(listing: &Listing, now: i64) -> ListingReport {
    let state = match listing.state {
        ListingState::Open if listing.expired(now) => ListingStateName::Expired,
        ListingState::Open => ListingStateName::Open,
        ListingState::Sold => ListingStateName::Sold,
        ListingState::Revoked => ListingStateName::Revoked,
    };
    let at =
        |ms: i64| Timestamp::from_unix_seconds(ms.div_euclid(1000)).unwrap_or_else(Timestamp::now);
    ListingReport {
        id: listing.id.clone(),
        seller: admin_account(listing.seller),
        slot: listing.slot,
        prefab: listing.prefab.clone(),
        count: listing.count,
        price: listing.price,
        state,
        listed: at(listing.listed_at),
        ends: at(listing.ends_at),
    }
}

/// trvd's world id as the admin protocol's.
pub(crate) fn admin_world(id: WorldId) -> libretrv_admin::WorldId {
    libretrv_admin::WorldId(u64::try_from(id.0).unwrap_or(0))
}

fn puppet_error(error: PuppetError) -> AdminError {
    match error {
        PuppetError::NotFound(_) => AdminError::not_found(error.to_string()),
        PuppetError::Refused(message) => AdminError::invalid_state(message),
        PuppetError::Gone => AdminError::internal(error.to_string()),
    }
}

/// Writes the audit row of `action` by `actor` on `target` (`account:<id>`, `puppet:<id>`), with
/// `note` saying what changed (local ids, prefabs and counts, never a player's name).
pub(crate) fn audit(
    store: &mut Store,
    actor: Actor,
    action: &str,
    target: &str,
    note: &str,
) -> Result<(), StoreError> {
    let record = AuditRecord {
        action,
        target: Some(target),
        note: Some(note),
        ..AuditRecord::default()
    };
    store.audit().record(actor, &record)?;
    Ok(())
}

/// A live club as `club.list` shows it.
fn club_summary(club: &libretrv_world::clubs::Club) -> libretrv_admin::results::ClubSummary {
    let invited =
        |m: &&libretrv_world::clubs::Member| m.rank == libretrv_world::clubs::Rank::INVITED;
    let invites = club.members.values().filter(invited).count();
    libretrv_admin::results::ClubSummary {
        id: u64::try_from(club.id.0).unwrap_or(0),
        name: club.name.clone(),
        vault: club.kind == libretrv_world::clubs::ClubType::Storage,
        members: u32::try_from(club.members.len() - invites).unwrap_or(u32::MAX),
        invites: u32::try_from(invites).unwrap_or(u32::MAX),
        world: admin_world(club.world),
    }
}

/// A piece `gear.restat` raised, as it shows it.
fn restatted_piece(
    piece: libretrv_world::gear::restat::Restatted,
) -> libretrv_admin::results::RestattedPiece {
    use libretrv_store::ItemHolder;
    let (holder, container) = match piece.holder {
        ItemHolder::Account { account, container } => {
            (format!("account:{account}"), Some(container))
        }
        ItemHolder::Chest(object) => (format!("chest:{object}"), None),
        ItemHolder::ClubChest { club, officer } => {
            let officer = if officer { ":officer" } else { "" };
            (format!("club:{club}{officer}"), None)
        }
    };
    let stats = (piece.stats.into_iter())
        .map(
            |(stat, op, before, after)| libretrv_admin::results::RestattedStat {
                stat,
                op,
                before,
                after,
            },
        )
        .collect();
    libretrv_admin::results::RestattedPiece {
        holder,
        container,
        slot: piece.slot,
        prefab: piece.prefab,
        rarity: piece.rarity,
        stats,
    }
}

/// A disbanded club as `club.detached` shows it.
fn detached_club(detached: libretrv_store::DetachedClub) -> libretrv_admin::results::DetachedClub {
    let club = detached.club;
    let disbanded = club.disbanded_at.unwrap_or(club.created_at);
    libretrv_admin::results::DetachedClub {
        id: u64::try_from(club.id.0).unwrap_or(0),
        name: club.name,
        vault: club.kind == 1,
        world: admin_world(club.world),
        disbanded_at: Timestamp::from_system_time(SystemTime::from(disbanded))
            .unwrap_or_else(Timestamp::now),
        chest_slots: detached.chest_slots,
        placed_slots: detached.placed_slots,
    }
}

/// A live club as `club.show` shows it: members by account id and rank, never by name.
fn club_report(
    book: &libretrv_world::clubs::Book,
    club: &libretrv_world::clubs::Club,
) -> libretrv_admin::results::ClubReport {
    use libretrv_admin::results::{ClubMemberRank, ClubRankPermissions};
    let members = club
        .members
        .iter()
        .map(|(&account, member)| ClubMemberRank {
            account: libretrv_admin::AccountId(u64::try_from(account.0).unwrap_or(0)),
            rank: member.rank.get(),
        });
    let ranks = (0..=8u8)
        .filter_map(libretrv_world::clubs::Rank::new)
        .map(|rank| {
            let setting = &club.ranks[usize::from(rank.get())];
            let held = club.permissions(book.data(), rank);
            ClubRankPermissions {
                rank: rank.get(),
                name: setting.name.clone(),
                permissions: held
                    .iter()
                    .map(libretrv_world::clubs::Permission::id)
                    .collect(),
                changed: setting.permissions.is_some(),
            }
        });
    libretrv_admin::results::ClubReport {
        club: club_summary(club),
        members: members.collect(),
        ranks: ranks.collect(),
    }
}

/// The refusal of a club request naming no live club.
fn no_club(club: &str) -> AdminError {
    AdminError::not_found(format!("no live club {club}"))
}

/// Where a puppet plays, for its audit rows: local ids only, never its name.
fn puppet_audit_note(report: &PuppetStatus) -> String {
    format!(
        "account:{} world:{}{}",
        report.account.0,
        report.world.0,
        if report.visible { " visible" } else { "" }
    )
}

/// A world as `world.list` shows it; `None` for a kind libretrv-admin has no name for.
fn world_summary(world: &World, areas: usize, players: usize) -> Option<WorldSummary> {
    let kind = admin_kind(world.kind)?;
    Some(WorldSummary {
        id: libretrv_admin::WorldId(u64::try_from(world.id.0).unwrap_or(0)),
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

/// The adventure ground of the served world `world` and the origins of its dungeons cleared
/// since it loaded (`world.zone`, `world.dungeons`).
fn adventure_of(
    host: &WorldHost,
    world: libretrv_store::WorldId,
) -> Result<(Arc<libretrv_world::AdventureGround>, Vec<[i32; 3]>), JobError> {
    let instance = host
        .registry()
        .instance(world)
        .ok_or_else(|| JobError::Refused(format!("world #{} is not served", world.0)))?;
    let ground = instance.adventure_ground().ok_or_else(|| {
        JobError::Refused(format!(
            "world #{} is no adventure world of a tier",
            world.0
        ))
    })?;
    let cleared = ground
        .mapped_dungeons()
        .iter()
        .map(|(_, dungeon)| dungeon.origin)
        .filter(|&origin| instance.dungeon_cleared(origin))
        .collect();
    Ok((ground, cleared))
}

/// A placed dungeon as `world.dungeons` and `world.zone` show it, its boss by `tuning`.
fn dungeon_summary(
    ground: &libretrv_world::AdventureGround,
    dungeon: &libretrv_world::dungeons::PlacedDungeon,
    cleared: &[[i32; 3]],
    tuning: &libretrv_world::data::Dungeons,
) -> libretrv_admin::results::DungeonSummary {
    use libretrv_world::dungeon_runs::{Roster, start_of};
    use libretrv_world::dungeons::KitClass;
    let origin = dungeon.origin;
    let biome = ground
        .zone_at(origin[0], origin[2])
        .map_or("highlands", |zone| ground.recipe().zones[zone].biome.name());
    let (low, high) = dungeon.extent();
    let kind = match dungeon.class {
        KitClass::Large | KitClass::FiveStar => "dungeon",
        KitClass::Recipe => "recipe",
        KitClass::Crowd => "crowd",
        KitClass::Outpost => "outpost",
        KitClass::Ship => "ship",
        KitClass::Prop => "prop",
        KitClass::Lair | KitClass::Unused => "lair",
    };
    let cleared_note = if cleared.contains(&origin) {
        " (cleared)"
    } else {
        ""
    };
    libretrv_admin::results::DungeonSummary {
        kit: dungeon.kit.name.clone(),
        kind: format!("{kind}{cleared_note}"),
        biome: biome.to_owned(),
        origin,
        start: start_of(dungeon),
        boss: Roster::of(dungeon, tuning).boss,
        span: [low[0], low[1], high[0], high[1]],
        placed_by_admin: ground.placed_kits().keys().any(|hex| {
            ground
                .dungeons_of(*hex)
                .iter()
                .any(|placed| placed.origin == origin)
        }),
    }
}

/// The portals `dungeon` of `ground` stands ([`libretrv_world::dungeon_runs::PortalPlan::of`]),
/// whether its boss room is sealed and whether a linked portal leads into it
/// ([`libretrv_world::dungeon_reach::DungeonReach`]).
fn dungeon_portals(
    ground: &libretrv_world::AdventureGround,
    dungeon: &libretrv_world::dungeons::PlacedDungeon,
    data: &libretrv_world::data::Data,
) -> libretrv_admin::results::DungeonPortals {
    use libretrv_admin::results::PlannedPortal;
    use libretrv_world::dungeon_reach::DungeonReach;
    use libretrv_world::dungeon_runs::{Portal, PortalPlan};
    let cells = ground.dungeon_cells(dungeon);
    let plan = PortalPlan::of(dungeon, &cells);
    let reach = DungeonReach::of(dungeon, &cells);
    let planned = |portals: &[Portal]| {
        let planned = portals.iter().map(|portal| PlannedPortal {
            prefab: data.prop_prefab(portal.prop).to_owned(),
            at: portal.at,
            to: portal.to,
            by_boss: reach.from_boss(portal.at),
            open: reach.from_open(portal.at),
        });
        planned.collect()
    };
    libretrv_admin::results::DungeonPortals {
        teleporters: planned(&plan.teleporters),
        quest: planned(&plan.quest),
        sealed: reach.sealed(),
        linked: reach.linked(&plan.teleporters),
        buried: reach.buried(),
    }
}

impl Backend {
    /// `server.net`: the accounting's totals (`crate::traffic`), the players named as `status`
    /// names them.
    fn net(&self) -> NetReport {
        let view = self.shared.traffic.report();
        let sessions = self.shared.registry.summaries();
        let bytes = |moved: crate::traffic::Moved| NetBytes {
            inbound: moved.read,
            outbound: moved.written,
        };
        let ms = |us: u32| f64::from(us) / 1000.0;
        let players = (view.players.iter())
            .map(|player| {
                let session = sessions.iter().find(|s| s.account.id == player.account);
                NetPlayer {
                    account: AccountLabel {
                        id: admin_account(player.account),
                        label: session.and_then(|s| s.account.label.clone()),
                    },
                    world: session.and_then(|s| s.world_name.clone()),
                    connections: player.connections,
                    bytes: bytes(player.moved),
                    rate: bytes(player.rate),
                    rtt_ms: player.tcp_rtt.map(|(rtt, _)| ms(rtt)),
                    rttvar_ms: player.tcp_rtt.map(|(_, var)| ms(var)),
                    retransmit_percent: (player.sent > 0)
                        .then(|| player.retransmitted as f64 * 100.0 / player.sent as f64),
                }
            })
            .collect();
        let budget = view.budget.map(|budget| NetBudget {
            bytes: budget.budget.bytes,
            period: match budget.budget.period {
                crate::traffic::BudgetPeriod::Day => "day",
                crate::traffic::BudgetPeriod::Month => "month",
            }
            .to_owned(),
            used: budget.used.both(),
            projected: budget.projected,
            ends: timestamp(budget.ends),
        });
        NetReport {
            uptime_s: view.uptime.as_secs(),
            players,
            anonymous: view.anonymous,
            total: bytes(view.total),
            rate: bytes(view.rate),
            day: view.day.to_string(),
            today: bytes(view.today),
            budget,
        }
    }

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

    /// Carries out `request` as `actor`: the admin socket's peer, or trvd itself for a chat line
    /// (`crate::chat_moderation`).
    pub(crate) async fn dispatch(
        &self,
        actor: Actor,
        request: Request,
    ) -> Result<Value, AdminError> {
        match request {
            Request::Status => to_result(&self.status()),
            Request::ServerNet => to_result(&self.net()),
            Request::ServerMetrics => to_result(&crate::operations::metrics(&self.shared)),
            Request::TelemetryReport(params) => {
                to_result(&self.shared.telemetry.report(params).await?)
            }
            Request::TelemetryExport(params) => {
                to_result(&self.shared.telemetry.export(params).await?)
            }
            Request::AccountList => {
                let now = time::OffsetDateTime::now_utc();
                let (accounts, logins) = self
                    .store(move |store| {
                        store.auth().purge_provisional(now)?;
                        Ok((store.accounts().list()?, store.auth().logins()?))
                    })
                    .await?;
                // A sign-up by first login not yet completed shows as such.
                let shown = |login: &libretrv_store::Login| {
                    if login.is_provisional() {
                        format!("{} (signing up)", login.login_name)
                    } else {
                        login.login_name.clone()
                    }
                };
                let listed = accounts.iter().map(|account| {
                    let login = logins.iter().find(|login| login.account == account.id);
                    AccountSummary {
                        login: login.map(shown),
                        ..summary(account)
                    }
                });
                to_result(&listed.collect::<Vec<_>>())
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
            Request::AuthTicket(params) => self.auth_ticket(params).await,
            Request::AuthRevoke(params) => self.auth_revoke(actor, params).await,
            Request::AccountBan(params) => {
                let (account, reason) = (params.account, params.reason);
                self.sanction(
                    actor,
                    SanctionKind::Ban,
                    account,
                    reason,
                    params.minutes,
                    None,
                )
                .await
            }
            Request::AccountMute(params) => {
                let (account, reason, channel) = (params.account, params.reason, params.channel);
                self.sanction(
                    actor,
                    SanctionKind::Mute,
                    account,
                    reason,
                    params.minutes,
                    channel,
                )
                .await
            }
            Request::AccountTradeBlock(params) => {
                let (account, reason) = (params.account, params.reason);
                self.sanction(
                    actor,
                    SanctionKind::Trade,
                    account,
                    reason,
                    params.minutes,
                    None,
                )
                .await
            }
            Request::AccountUnban(params) => self.lift(actor, SanctionKind::Ban, params).await,
            Request::AccountUnmute(params) => self.lift(actor, SanctionKind::Mute, params).await,
            Request::AccountTradeUnblock(params) => {
                self.lift(actor, SanctionKind::Trade, params).await
            }
            Request::AccountRecord(params) => self.record(params).await,
            Request::AccountNote(params) => {
                let author = self.author(actor);
                self.note(actor, author, params).await
            }
            Request::AccessDeny(params) => self.deny(actor, params).await,
            Request::AccessUndeny(params) => self.undeny(actor, params).await,
            Request::AccessDenied(params) => self.denied(params).await,
            Request::PlayerCommand(params) => self.player_command(actor, params).await,
            // The endpoint answers it itself (`libretrv_admin::serve`); a chat line never asks.
            Request::AdminRole => Err(AdminError::internal("admin.role is the endpoint's")),
            Request::AccountSanctions(params) => self.sanctions(params).await,
            Request::SessionKick(params) => self.kick(actor, params).await,
            Request::ReportsList(params) => self.reports(params).await,
            Request::ReportsResolve(params) => self.resolve(actor, params).await,
            Request::ServerSay(params) => self.say(actor, params).await,
            Request::ServerMotd(params) => self.motd(actor, params).await,
            Request::ServerLock(params) => self.lock(actor, params).await,
            Request::ServerShutdown(params) => self.shutdown(actor, params).await,
            Request::ServerState => to_result(&self.server_state().await?),
            Request::ServerBackup => self.backup(actor).await,
            Request::AccountRename(params) => self.rename(actor, params).await,
            Request::AccountReclaimNames(params) => self.reclaim_names(actor, params).await,
            Request::AuthStatus => self.auth_status().await,
            Request::AuthSignup(params) => self.auth_signup(actor, params).await,
            Request::AuthSessions(params) => self.auth_sessions(params).await,
            Request::InviteCreate(params) => self.invite_create(actor, params).await,
            Request::InviteList => self.invite_list().await,
            Request::InviteRevoke(params) => self.invite_revoke(actor, params).await,
            Request::RedeemCreate(params) => self.redeem_create(actor, params).await,
            Request::AccountSetupCode(params) => self.setup_code(actor, params).await,
            Request::AccountPending => self.pending().await,
            Request::AccountAllowPending(params)
                if auth::sign_up_token(&params.token).is_some() =>
            {
                self.approve(actor, &params.token).await
            }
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
            // An armed account's next login goes through the relay, so without one every login of
            // it would be refused.
            Request::ImportArm(_) => Err(AdminError::invalid_state(
                "this build has no import relay to import the profile again with",
            )),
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
                        libretrv_admin::MergeMode::Merge => ApplyMode::Merge,
                        libretrv_admin::MergeMode::RemoteWins => ApplyMode::RemoteWins,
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
                // Each world as its own thread has it, the others as the store thread's host.
                let listed = self.store(|store| Ok(store.worlds().list()?)).await?;
                let mut summaries: Vec<WorldSummary> = Vec::new();
                for world in listed {
                    let host = self.host_of_world(world.id);
                    let summary = Self::run_on(host, move |store, host| {
                        summary_on_host(store, host, &world)
                    })
                    .await?;
                    summaries.extend(summary);
                }
                to_result(&summaries)
            }
            Request::WorldCreate(params) => self.create_world(actor, params).await,
            Request::WorldAssign(params) => self.assign_world(actor, params).await,
            Request::WorldTp(params) => self.world_tp(actor, params).await,
            Request::WorldReset(params) => {
                let (summary, removed) = self
                    .on_world(params.world.clone(), move |store, host| {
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
            Request::WorldZone(params) => {
                let report = self
                    .on_world(params.world.clone(), move |store, host| {
                        let world = resolve_world(store, &params.world)?;
                        let (ground, cleared) = adventure_of(host, world.id)?;
                        let tuning = host.registry().content().data.tuning().dungeons;
                        let summary = summary_on_host(store, host, &world)?
                            .ok_or_else(|| JobError::Refused("not a listed world".into()))?;
                        let (x, z) = (params.x, params.z);
                        let zone = ground.zone_at(x, z);
                        let dungeon = ground
                            .dungeons_covering(x, z, 0)
                            .first()
                            .map(|dungeon| dungeon_summary(&ground, dungeon, &cleared, &tuning));
                        Ok(libretrv_admin::results::ZoneReport {
                            world: summary,
                            at: [x, z],
                            zone: zone.and_then(|zone| u32::try_from(zone).ok()),
                            biome: zone
                                .map(|zone| ground.recipe().zones[zone].biome.name().to_owned()),
                            level: ground.world().tier.get(),
                            height: Some(ground.top_solid(x, z)),
                            dungeon,
                        })
                    })
                    .await?;
                to_result(&report)
            }
            Request::WorldDungeons(params) => {
                let list = self
                    .on_world(params.world.clone(), move |store, host| {
                        let world = resolve_world(store, &params.world)?;
                        let (ground, cleared) = adventure_of(host, world.id)?;
                        let tuning = host.registry().content().data.tuning().dungeons;
                        let summary = summary_on_host(store, host, &world)?
                            .ok_or_else(|| JobError::Refused("not a listed world".into()))?;
                        let mut dungeons: Vec<_> = ground
                            .mapped_dungeons()
                            .iter()
                            .map(|(_, dungeon)| {
                                dungeon_summary(&ground, dungeon, &cleared, &tuning)
                            })
                            .collect();
                        dungeons.sort_by_key(|dungeon| dungeon.origin);
                        Ok(libretrv_admin::results::DungeonList {
                            world: summary,
                            dungeons,
                        })
                    })
                    .await?;
                to_result(&list)
            }
            Request::WorldDungeonPlace(params) => {
                let (hosted, summary, dungeon) = self
                    .on_world(params.world.clone(), move |store, host| {
                        let world = resolve_world(store, &params.world)?;
                        let (hosted, dungeon, ground) =
                            host.place_dungeon(store, actor, world.id, &params.kit, params.at)?;
                        let summary = summary_on_host(store, host, &hosted.world)?
                            .ok_or_else(|| JobError::Refused("not a listed world".into()))?;
                        let data = &host.registry().content().data;
                        let mut placed =
                            dungeon_summary(&ground, &dungeon, &[], &data.tuning().dungeons);
                        placed.placed_by_admin = true;
                        let portals = dungeon_portals(&ground, &dungeon, data);
                        Ok((hosted, summary, (placed, portals)))
                    })
                    .await?;
                let (dungeon, portals) = dungeon;
                self.remake_served(&hosted);
                info!(world = %hosted.world.id, kit = %dungeon.kit, "dungeon placed by an admin");
                to_result(&libretrv_admin::results::DungeonPlaced {
                    world: summary,
                    dungeon,
                    players: 0,
                    portals,
                })
            }
            Request::WorldPlaceObject(params) => {
                let placed = self
                    .on_world(params.world.clone(), move |store, host| {
                        let world = resolve_world(store, &params.world)?;
                        let rotation = params.rotation.unwrap_or(0);
                        let object = host
                            .place_object_for_admin(
                                store,
                                actor,
                                world.id,
                                params.prefab.as_str(),
                                params.at,
                                rotation,
                            )
                            .map_err(|refusal| JobError::Refused(refusal.to_string()))?;
                        let summary = summary_on_host(store, host, &world)?
                            .ok_or_else(|| JobError::Refused("not a listed world".into()))?;
                        Ok(libretrv_admin::results::ObjectPlaced {
                            world: summary,
                            object: object.path.clone(),
                            at: object.cell.to_array(),
                            rotation,
                            id: object.id.0,
                        })
                    })
                    .await?;
                to_result(&placed)
            }
            Request::WorldRegen(params) => self.world_regen(actor, params).await,
            Request::WorldPvp(params) => {
                let (summary, changed) = self
                    .on_world(params.world.clone(), move |store, host| {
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
                    .on_world(params.world.clone(), move |store, host| {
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
                let bounds = libretrv_store::Aabb::new(params.aabb.min(), params.aabb.max())
                    .map_err(|invalid| AdminError::invalid_params(invalid.to_string()))?;
                let created = self
                    .on_world(params.world.clone(), move |store, host| {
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
                    libretrv_store::AreaId(i64::try_from(params.area_id.0).unwrap_or(i64::MAX));
                let removed = self
                    .on_world(params.world.clone(), move |store, host| {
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
                // Read on the world host, where every change of them is made; the rows alone, so
                // a world stopped idle is not served for them.
                let areas = self
                    .on_world_rows(params.world.clone(), move |store, _host| {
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
                to_result(&reports)
            }
            Request::PuppetStatus(params) => {
                let report = self
                    .shared
                    .puppets
                    .report(params.puppet)
                    .await
                    .map_err(puppet_error)?;
                to_result(&report)
            }
            Request::PuppetAct(params) => {
                let name = params.action.name();
                let report = match params.action {
                    libretrv_admin::PuppetAction::World { world } => {
                        let world = self
                            .store(move |store| resolve_world(store, &world))
                            .await?;
                        self.shared
                            .puppets
                            .relocate(&self.shared, params.puppet, world.id)
                            .await
                    }
                    action => self.shared.puppets.act(params.puppet, action).await,
                }
                .map_err(puppet_error)?;
                info!(
                    puppet = report.id,
                    action = name,
                    "puppet told to act by an admin"
                );
                self.audit_puppet(actor, "puppet.act", report.id, name.to_owned())
                    .await;
                to_result(&report)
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
                to_result(&report)
            }
            Request::BenchSet(params) => self.set_bench(actor, params).await,
            Request::BenchShow(params) => to_result(&self.shared.bench.show(params.seconds).await),
            Request::BenchStop => {
                let last = self.shared.bench.stop().await;
                if last.world.is_some() {
                    self.audit_bench(actor, "bench.stop", &last).await;
                }
                to_result(&last)
            }
            Request::InventoryGrant(params) => {
                let id = self.account_id(params.account).await?;
                let stack = ItemStack::new(params.prefab.as_str(), params.count);
                let note = format!("{} of {}", params.count, params.prefab);
                self.grant(actor, "inventory.grant", id, stack, note, None)
                    .await
            }
            Request::GearRestat(params) => to_result(&self.restat_gear(actor, params.apply).await?),
            Request::GearGrant(params) => {
                let id = self.account_id(params.account.clone()).await?;
                let made = self
                    .world(move |_, host| {
                        grants::piece(
                            host.registry().content(),
                            host.looks(),
                            &params,
                            roll_seed(),
                        )
                    })
                    .await?;
                self.grant_made(actor, "gear.grant", id, made).await
            }
            Request::GemGrant(params) => {
                let id = self.account_id(params.account.clone()).await?;
                let made = self
                    .world(move |_, host| {
                        grants::gem(host.registry().content(), &params, roll_seed())
                    })
                    .await?;
                self.grant_made(actor, "gem.grant", id, made).await
            }
            Request::XpGrant(params) => {
                let id = self.account_id(params.account).await?;
                let class = params.class.map(|class| class.as_str().to_owned());
                self.change_progress(
                    actor,
                    "xp.grant",
                    id,
                    class,
                    ProgressChange::Gain(params.amount),
                )
                .await
            }
            Request::LevelSet(params) => {
                let id = self.account_id(params.account).await?;
                let class = params.class.map(|class| class.as_str().to_owned());
                self.change_progress(
                    actor,
                    "level.set",
                    id,
                    class,
                    ProgressChange::SetLevel(params.level),
                )
                .await
            }
            Request::SubclassSet(params) => {
                let id = self.account_id(params.account).await?;
                let report = self
                    .for_account(id, move |store, host| {
                        let account = existing(store, id)?;
                        let (class, subclass) = (params.class.as_str(), params.subclass.as_ref());
                        let subclass = subclass.map(libretrv_admin::ClassName::as_str);
                        let online = host.admin_subclass(store, actor, id, (class, subclass))?;
                        Ok(libretrv_admin::results::SubclassReport {
                            account: label(&account),
                            online,
                            class: class.to_owned(),
                            subclass: subclass.map(str::to_owned),
                        })
                    })
                    .await?;
                to_result(&report)
            }
            Request::ProgressionShow(params) => {
                let id = self.account_id(params.account).await?;
                account_report!(self, id, |store, host, account| {
                    let (online, systems) = host.admin_progression(store, id);
                    Ok(progression_report(account, online, systems))
                })
            }
            Request::ProgressionSet(params) => {
                let id = self.account_id(params.account).await?;
                account_report!(self, id, |store, host, account| {
                    let asked = (params.system.as_str(), params.node.as_str(), params.action);
                    host.admin_set_progression(store, actor, id, asked)?;
                    let (online, systems) = host.admin_progression(store, id);
                    Ok(progression_report(account, online, systems))
                })
            }
            Request::MasteryGrant(params) => {
                let id = self.account_id(params.account).await?;
                self.change_mastery(
                    actor,
                    ("mastery.grant", params.track),
                    id,
                    ProgressChange::Gain(params.amount),
                )
                .await
            }
            Request::MasterySet(params) => {
                let id = self.account_id(params.account).await?;
                self.change_mastery(
                    actor,
                    ("mastery.set", params.track),
                    id,
                    ProgressChange::SetLevel(params.level),
                )
                .await
            }
            Request::AccountPrivilege(params) => {
                let id = self.account_id(params.account).await?;
                let privilege = match params.level {
                    libretrv_admin::PrivilegeName::Staff => crate::world::host::STAFF_PRIVILEGE,
                    libretrv_admin::PrivilegeName::Player => crate::world::host::PLAYER_PRIVILEGE,
                    libretrv_admin::PrivilegeName::Developer => {
                        crate::world::host::DEVELOPER_PRIVILEGE
                    }
                };
                let report = self
                    .for_account(id, move |store, host| {
                        let account = existing(store, id)?;
                        let online = host.change_privilege(store, actor, id, privilege)?;
                        Ok(libretrv_admin::results::PrivilegeReport {
                            account: label(&account),
                            online,
                            privilege,
                        })
                    })
                    .await?;
                to_result(&report)
            }
            Request::AccountCollections(params) => {
                let id = self.account_id(params.account).await?;
                let all = params.mode == libretrv_admin::CollectionsMode::All;
                let report = self
                    .for_account(id, move |store, host| {
                        let account = existing(store, id)?;
                        let (online, power_rank, light) =
                            host.switch_collections(store, actor, id, all)?;
                        Ok(libretrv_admin::results::CollectionsModeReport {
                            account: label(&account),
                            mode: params.mode,
                            online,
                            power_rank,
                            light,
                        })
                    })
                    .await?;
                to_result(&report)
            }
            Request::WalletGrant(params) => {
                let id = self.account_id(params.account).await?;
                let currency = match params.currency {
                    libretrv_admin::CurrencyName::Credits => libretrv_store::Currency::Credits,
                    libretrv_admin::CurrencyName::Cubits => libretrv_store::Currency::Cubits,
                };
                let report = self
                    .for_account(id, move |store, host| {
                        let account = existing(store, id)?;
                        let wallet = store.wallets().grant(actor, id, currency, params.amount)?;
                        Ok(libretrv_admin::results::WalletReport {
                            account: label(&account),
                            online: host.show_wallet(id, &wallet),
                            currency: params.currency,
                            amount: params.amount,
                        })
                    })
                    .await?;
                info!(account = %id, "wallet changed by an admin");
                to_result(&report)
            }
            Request::StoreGrant(params) => {
                let id = self.account_id(params.account).await?;
                let shared = Arc::clone(&self.shared);
                let report = self
                    .for_account(id, move |store, host| {
                        let account = existing(store, id)?;
                        let catalog = &shared.catalog;
                        let product = match (&params.product, &params.entitlement) {
                            (Some(product), _) => catalog.product(product),
                            (None, Some(list)) => catalog.list(list),
                            (None, None) => None,
                        };
                        let product = product.ok_or_else(|| {
                            JobError::Refused("no store product or named list of that id".into())
                        })?;
                        let admin = crate::world::content::Cost::Admin(actor);
                        let given = host
                            .grant_product(store, id, product, admin)
                            .map_err(|refusal| JobError::Refused(store_refusal(refusal)))?;
                        Ok(libretrv_admin::results::StoreGrantReport {
                            account: label(&account),
                            online: given.online,
                            product: params.product,
                            entitlement: params.entitlement,
                        })
                    })
                    .await?;
                info!(account = %id, "a store product granted by an admin");
                to_result(&report)
            }
            Request::ClaimsList(params) => {
                let id = self.account_id(params.account).await?;
                account_report!(self, id, |store, _, account| {
                    let claims = store.claims().list(id)?.into_iter().map(|row| ClaimListed {
                        key: row.template.unwrap_or_else(|| "ad-hoc".into()),
                        state: match row.state {
                            libretrv_store::claims::UNCLAIMED => "unclaimed",
                            libretrv_store::claims::CLAIMED => "claimed",
                            _ => "expired",
                        }
                        .to_owned(),
                        seen: row.seen,
                        shown: row.shown,
                        given_at: row.given_at,
                        expires_at: row.expires_at,
                    });
                    let claims = claims.collect();
                    Ok(libretrv_admin::results::ClaimsReport { account, claims })
                })
            }
            Request::MetricsShow(params) => {
                let id = self.account_id(params.account).await?;
                account_report!(self, id, |store, host, account| {
                    host.write_tallies(store, Some(id));
                    let metrics = store.metrics().load(id)?;
                    Ok(libretrv_admin::results::MetricsReport {
                        account,
                        metrics: metrics_named(metrics),
                    })
                })
            }
            Request::BadgesList(params) => {
                let id = self.account_id(params.account).await?;
                account_report!(self, id, |store, host, account| {
                    Ok(libretrv_admin::results::BadgesReport {
                        account,
                        groups: host.badges_of(store, id)?,
                    })
                })
            }
            Request::BadgesGrant(params) => {
                let id = self.account_id(params.account).await?;
                account_report!(self, id, |store, host, account| {
                    let tier = (params.group.as_str(), params.rank);
                    host.grant_badge(store, actor, id, tier)
                        .map_err(JobError::Refused)?;
                    Ok(libretrv_admin::results::BadgesReport {
                        account,
                        groups: host.badges_of(store, id)?,
                    })
                })
            }
            Request::TitlesList(params) => {
                let id = self.account_id(params.account).await?;
                account_report!(self, id, |store, host, account| {
                    Ok(host.titles_report(store, id, account)?)
                })
            }
            Request::TitlesGrant(params) => {
                let id = self.account_id(params.account).await?;
                account_report!(self, id, |store, host, account| {
                    let colour = params
                        .colour
                        .map(|colour| (colour, params.days.unwrap_or(7)));
                    let asked = (params.title.as_deref(), colour, params.remove);
                    host.admin_titles(store, actor, id, asked)
                        .map_err(|refusal| JobError::Refused(refusal.to_string()))?;
                    Ok(host.titles_report(store, id, account)?)
                })
            }
            Request::AdventuresShow(params) => {
                let id = self.account_id(params.account).await?;
                account_report!(self, id, |store, host, account| {
                    Ok(host.adventures_report(store, id, account))
                })
            }
            Request::AdventuresGrant(params) => {
                let id = self.account_id(params.account).await?;
                account_report!(self, id, |store, host, account| {
                    host.grant_adventure(store, actor, id, &params.id)
                        .map_err(|refusal| JobError::Refused(refusal.to_string()))?;
                    Ok(host.adventures_report(store, id, account))
                })
            }
            Request::AdventuresComplete(params) => {
                let id = self.account_id(params.account).await?;
                account_report!(self, id, |store, host, account| {
                    host.finish_adventure(store, actor, id, &params.id)
                        .map_err(|refusal| JobError::Refused(refusal.to_string()))?;
                    Ok(host.adventures_report(store, id, account))
                })
            }
            Request::GoldenThreadShow(params) => {
                let id = self.account_id(params.account).await?;
                account_report!(self, id, |store, host, account| {
                    Ok(host.golden_thread_report(store, id, account))
                })
            }
            Request::GoldenThreadSet(params) => {
                let id = self.account_id(params.account).await?;
                account_report!(self, id, |store, host, account| {
                    let change = GoldenThreadChange::Past(&params.step);
                    host.change_golden_thread(store, actor, id, change)
                        .map_err(|refusal| JobError::Refused(refusal.to_string()))?;
                    Ok(host.golden_thread_report(store, id, account))
                })
            }
            Request::GoldenThreadReset(params) => {
                let id = self.account_id(params.account).await?;
                account_report!(self, id, |store, host, account| {
                    let change = GoldenThreadChange::Reset;
                    host.change_golden_thread(store, actor, id, change)
                        .map_err(|refusal| JobError::Refused(refusal.to_string()))?;
                    Ok(host.golden_thread_report(store, id, account))
                })
            }
            Request::MetricsSet(params) => {
                let id = self.account_id(params.account).await?;
                let named = player_metric(&params.metric);
                let soul = params.metric.strip_prefix("DragonSouls");
                let soul = soul
                    .and_then(|d| d.parse::<i64>().ok())
                    .map(|d| SOULS_ROW + d);
                let metric = named.or(soul).or_else(|| params.metric.parse().ok());
                let metric = metric.and_then(|m| usize::try_from(m).ok());
                let souls = (SOULS_ROW as usize)..(SOULS_ROW as usize + DRAGONS);
                let metric =
                    metric.filter(|m| (1..PLAYER_METRICS.len()).contains(m) || souls.contains(m));
                let Some(metric) = metric else {
                    return Err(AdminError::invalid_params(format!(
                        "no counter {}: name a KPlayerMetric, or its number 1 to {}, or \
                         DragonSouls and a dragon 0 to {}",
                        params.metric,
                        PLAYER_METRICS.len() - 1,
                        DRAGONS - 1
                    )));
                };
                let value = params.value;
                if souls.contains(&metric) && value < 0 {
                    return Err(AdminError::invalid_params("a dragon's souls are 0 or more"));
                }
                account_report!(self, id, |store, host, account| {
                    let metrics = host.set_metric(store, actor, id, (metric, value))?;
                    Ok(libretrv_admin::results::MetricsReport {
                        account,
                        metrics: metrics_named(metrics),
                    })
                })
            }
            Request::BoardsShow(params) => {
                self.on_world_threads(|store, host| host.write_tallies(store, None))
                    .await?;
                let report = self
                    .world(move |store, host| {
                        let board = params.board;
                        let period = host.board_period(board, params.last, false);
                        let (ends, wall) = period.map_err(JobError::Refused)?;
                        let rows = host.ranked(store, board, wall)?;
                        Ok(board_report((board, ends), None, rows))
                    })
                    .await?;
                to_result(&report)
            }
            Request::BoardsClear(params) => {
                let account = match params.account {
                    Some(account) => Some(self.account_id(account).await?),
                    None => None,
                };
                let board = params.board;
                let period = self.world(move |_, host| {
                    (host.board_period(board, false, true)).map_err(JobError::Refused)
                });
                let (ends, wall) = period.await?;
                // The worlds' players' scores first, so that no flush writes them again.
                self.on_world_threads(move |_, host| host.clear_board(board, ends, account))
                    .await?;
                let report = self
                    .world(move |store, host| {
                        host.clear_board(board, ends, account);
                        let removed = store.metrics().clear(actor, (board, ends), account)?;
                        let rows = host.ranked(store, board, wall)?;
                        let removed = Some(u64::try_from(removed).unwrap_or(u64::MAX));
                        Ok(board_report((board, ends), removed, rows))
                    })
                    .await?;
                to_result(&report)
            }
            Request::ClaimsGrant(params) => {
                let id = self.account_id(params.account).await?;
                let count = params.count.unwrap_or(1);
                let items = (params.item.iter())
                    .map(|item| (item.as_str().to_owned(), count))
                    .collect();
                let adhoc = adhoc_gift(items, params.text.as_deref(), "GiftFromTrove")?;
                let gift = params.key.map_or(Gift::AdHoc(adhoc), Gift::Template);
                let report = self
                    .for_account(id, move |store, host| {
                        let account = label(&existing(store, id)?);
                        let online = host.give_gift(store, actor, id, gift)?;
                        Ok(libretrv_admin::results::ClaimGranted { account, online })
                    })
                    .await?;
                info!(account = %id, "a claim granted by an admin");
                to_result(&report)
            }
            Request::DailySet(params) => {
                let id = self.account_id(params.account).await?;
                let set = DailySet {
                    stars: params.stars,
                    fills: params.fills,
                    new_day: params.new_day,
                    login_day: params.login_day,
                };
                account_report!(self, id, |store, host, account| {
                    let (bar, days, online) = host.set_daily(store, actor, id, set)?;
                    Ok(libretrv_admin::results::DailyReport {
                        account,
                        online,
                        stars: bar.stars,
                        fills: bar.fills,
                        day_ends: bar.day_ends,
                        login_days: (days.unlocked + 1, days.claimed + 1),
                    })
                })
            }
            Request::TomeSet(params) => {
                let id = self.account_id(params.account).await?;
                let set = TomeSet {
                    charge: params.charge,
                    auto: params.auto,
                    clear: params.clear,
                };
                account_report!(self, id, |store, host, account| {
                    let (tomes, online) = host.set_tome(store, actor, id, set)?;
                    Ok(libretrv_admin::results::TomeReport {
                        account,
                        online,
                        charge: tomes.charge,
                        auto: tomes.auto,
                        cooling: tomes.cooling,
                    })
                })
            }
            Request::RestedSet(params) => {
                let id = self.account_id(params.account).await?;
                let minutes = params.minutes;
                account_report!(self, id, |store, host, account| {
                    let shown = host.set_rested(store, actor, id, minutes)?;
                    Ok(libretrv_admin::results::RestedReport {
                        account,
                        online: shown.online,
                        minutes: shown.left_ms as f64 / 60_000.0,
                        percent: shown.percent,
                        paused: shown.paused,
                    })
                })
            }
            // The hold is one cell every host shares: set on the store thread's host, each world
            // thread's next tick tells it (`crate::world::host::challenges`).
            Request::ChallengeShow => {
                let report = self.world(|_, host| Ok(host.challenge_report())).await?;
                to_result(&report)
            }
            Request::ChallengeStart(params) => {
                let report = self
                    .world(move |store, host| {
                        let (key, minutes) = (&params.key, params.minutes);
                        Ok(host.start_challenge(store, actor, key, minutes)?)
                    })
                    .await?;
                info!("a challenge started by an admin");
                to_result(&report)
            }
            Request::ChallengeStop => {
                let report = self
                    .world(move |store, host| Ok(host.stop_challenge(store, actor)))
                    .await?;
                info!("the challenge stopped by an admin");
                to_result(&report)
            }
            Request::PvpOpen(params) => {
                let mode = params.mode.clone();
                let report = crate::travel::open_pvp(&self.shared, params)
                    .await
                    .map_err(|refusal| match refusal {
                        PvpRefusal::NoMode(_) | PvpRefusal::NoMap(_) => {
                            AdminError::invalid_params(refusal.to_string())
                        }
                        PvpRefusal::NoArchive | PvpRefusal::Unserved(_) => {
                            AdminError::invalid_state(refusal.to_string())
                        }
                    })?;
                info!(%actor, mode, world = %report.world, "a PvP match opened by an admin");
                to_result(&report)
            }
            Request::PvpShow => to_result(&crate::travel::pvp_reports(&self.shared).await),
            Request::CollectionGrant(params) => self.change_collections(actor, params, true).await,
            Request::CollectionRemove(params) => {
                self.change_collections(actor, params, false).await
            }
            Request::CollectionList(params) => {
                let id = self.account_id(params.account).await?;
                let kind = params.kind.map(CollectionKindName::kind);
                let report = self
                    .for_account(id, move |store, host| {
                        let account = existing(store, id)?;
                        let held = host.collections_of(store, id, kind)?;
                        let mode = if held.all {
                            libretrv_admin::CollectionsMode::All
                        } else {
                            libretrv_admin::CollectionsMode::Earned
                        };
                        let kinds = held.kinds.into_iter().filter_map(|held| {
                            let earned = held.earned.into_iter();
                            Some(CollectionKindHeld {
                                kind: CollectionKindName::of(held.kind)?,
                                owned: held.owned,
                                total: held.total,
                                earned: earned
                                    .map(|(key, default)| HeldCollectable { key, default })
                                    .collect(),
                                unlocked: Vec::new(),
                            })
                        });
                        let mut report = CollectionListReport {
                            account: label(&account),
                            mode,
                            online: held.online,
                            power_rank: held.power_rank,
                            light: held.light,
                            kinds: kinds.collect(),
                        };
                        let recipes = host.recipes_of(store, id);
                        let recipe = CollectionKindName::Recipe;
                        if params.kind.is_none_or(|kind| kind == recipe) && recipes.total > 0 {
                            let held = CollectionKindHeld {
                                kind: recipe,
                                owned: recipes.known,
                                total: recipes.total,
                                earned: Vec::new(),
                                unlocked: recipes.unlocked,
                            };
                            report.kinds.insert(0, held);
                        }
                        Ok(report)
                    })
                    .await?;
                to_result(&report)
            }
            Request::InventoryRemove(params) => {
                let id = self.account_id(params.account).await?;
                let kind = container_kind(params.container);
                let at = usize::try_from(params.slot).unwrap_or(usize::MAX);
                let report = self
                    .for_account(id, move |store, host| {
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
                    .for_account(id, move |store, host| {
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
                            made: None,
                        })
                    })
                    .await?;
                to_result(&report)
            }
            Request::ItemSearch(params) => {
                let kind = match params.kind {
                    ItemSearchKind::Any => ItemKind::Any,
                    ItemSearchKind::Gear => ItemKind::Gear,
                    ItemSearchKind::Gem => ItemKind::Gem,
                    ItemSearchKind::Equipment => ItemKind::Equipment,
                    ItemSearchKind::Holdable => ItemKind::Holdable,
                };
                let limit = usize::try_from(params.limit.unwrap_or(ITEM_SEARCH_LIMIT))
                    .unwrap_or(usize::MAX);
                let query = params.query;
                let found = self
                    .world(move |_, host| {
                        Ok(host
                            .registry()
                            .content()
                            .find_items(query.as_str(), kind, limit))
                    })
                    .await?;
                let matches = found
                    .items
                    .into_iter()
                    .map(|item| ItemMatch {
                        prefab: item.prefab,
                        name: item.name,
                        rarity: item.rarity,
                        rarity_name: item_rarity::name(item.rarity)
                            .unwrap_or_default()
                            .to_owned(),
                        item_type: item_type::name(item.item_type)
                            .filter(|_| item.item_type != item_type::NONE)
                            .unwrap_or_default()
                            .to_owned(),
                        category: item.category,
                        exact: item.exact,
                    })
                    .collect();
                to_result(&ItemMatches {
                    matches,
                    total: u32::try_from(found.total).unwrap_or(u32::MAX),
                })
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
            Request::ServerReload => self.server_reload(actor).await,
            Request::AccountSnapshots(params) => self.snapshots(params.account).await,
            Request::AccountRestore(params) => self.restore(actor, params).await,
            Request::AccountExport(params) => self.export(actor, params.account).await,
            Request::AccountDelete(params) => self.delete(actor, params).await,
            Request::EconomyFlow(params) => self.economy_flow(params).await,
            Request::TradeHistory(params) => self.trade_history(params).await,
            Request::ClaimsGrantAll(params) => self.grant_all(actor, params).await,
            Request::MobList => to_result(&libretrv_admin::results::MobList {
                mobs: self
                    .shared
                    .world_content
                    .get()
                    .data
                    .roster()
                    .map(|(_, mob)| mob.name.clone())
                    .collect(),
                available: self.shared.mobs.is_some(),
                spawn_max: u32::try_from(crate::chat::max_spawn_count(
                    &self.shared.world_content.get().data,
                ))
                .unwrap_or(libretrv_admin::MOB_SPAWN_MAX)
                .min(libretrv_admin::MOB_SPAWN_MAX),
            }),
            Request::MobSpawn(params) => self.mob_spawn(actor, params).await,
            Request::MobTitan(params) => self.mob_titan(actor, params).await,
            Request::MobDespawn(params) => self.mob_despawn(actor, params.account).await,
            Request::MobKill(params) => self.mob_kill(actor, params).await,
            Request::TowerRun(params) => self.tower_run(actor, params).await,
            Request::PlayerWhere(params) => {
                let (id, account) = self.online_account(params.account).await?;
                let found = self
                    .for_account(id, move |_, host| Ok(host.whereabouts(id)))
                    .await?
                    .ok_or_else(|| not_in_world(id))?;
                let position = found.position;
                to_result(&libretrv_admin::results::PlayerWhereabouts {
                    account,
                    world: admin_world(found.world),
                    world_name: found.name,
                    position: [position.x, position.y, position.z],
                    players: u32::try_from(found.players).unwrap_or(u32::MAX),
                    mobs: u32::try_from(found.objects).unwrap_or(u32::MAX),
                    move_strikes: found.strikes,
                })
            }
            Request::CornerstoneImport(params) => self.import_cornerstone(actor, params).await,
            Request::ClubList => {
                let book = self.shared.clubs.read();
                to_result(&book.clubs().map(club_summary).collect::<Vec<_>>())
            }
            Request::ClubShow(params) => {
                let club = self.club(&params.club)?;
                let book = self.shared.clubs.read();
                let found = book.club(club).ok_or_else(|| no_club(&params.club))?;
                to_result(&club_report(&book, found))
            }
            Request::ClubDisband(params) => {
                let club = self.club(&params.club)?;
                let summary = {
                    let book = self.shared.clubs.read();
                    book.club(club).map(club_summary)
                };
                let summary = summary.ok_or_else(|| no_club(&params.club))?;
                crate::clubs::disband_by_admin(&self.shared, actor, club)
                    .await
                    .map_err(AdminError::internal)?;
                to_result(&summary)
            }
            Request::ClubDetached => {
                let detached = self
                    .store(|store| store.clubs().detached().map_err(JobError::Store))
                    .await?;
                to_result(&detached.into_iter().map(detached_club).collect::<Vec<_>>())
            }
            Request::ClubRestore(params) => {
                let master = self.account_id(params.master).await?;
                let club = libretrv_world::clubs::ClubId(params.club.cast_signed());
                let restored = crate::clubs::restore_by_admin(&self.shared, actor, club, master);
                let club = restored.await?;
                let book = self.shared.clubs.read();
                let found = book
                    .club(club)
                    .ok_or_else(|| no_club(&club.0.to_string()))?;
                to_result(&club_summary(found))
            }
            Request::ClubPurge(params) => {
                let club = libretrv_world::clubs::ClubId(params.club.cast_signed());
                let row = self
                    .store(move |store| Ok(store.clubs().get(club)?))
                    .await?;
                let row = row.ok_or_else(|| no_club(&params.club.to_string()))?;
                let loaded = (self.shared.worlds.all().into_iter())
                    .any(|instance| instance.world.id == row.world);
                if loaded {
                    return Err(AdminError::invalid_state(format!(
                        "club {club}'s world is loaded; purge it once the world unloads"
                    )));
                }
                let purged = self
                    .store(move |store| Ok(store.clubs().purge(actor, club)?))
                    .await?;
                to_result(&libretrv_admin::results::PurgedClub {
                    id: params.club,
                    world: admin_world(purged.world),
                    edits: purged.edits,
                    objects: purged.objects,
                })
            }
            Request::GardenList(params) => {
                let id = self.account_id(params.account).await?;
                let report = self
                    .for_account(id, move |store, host| {
                        let account = existing(store, id)?;
                        let (garden, standing) = host.registry().garden_of(store, id)?;
                        let mut counts: BTreeMap<(&str, &str), u32> = BTreeMap::new();
                        for entry in &garden {
                            *counts.entry(entry.counted()).or_default() += 1;
                        }
                        let plants = counts.into_iter().map(|((plant, state), count)| {
                            let (plant, state) = (plant.to_owned(), state.to_owned());
                            GardenCount {
                                plant,
                                state,
                                count,
                            }
                        });
                        Ok(GardenReport {
                            account: label(&account),
                            standing,
                            plants: plants.collect(),
                        })
                    })
                    .await?;
                to_result(&report)
            }
            Request::GardenAge(params) => {
                let id = self.account_id(params.account).await?;
                account_report!(self, id, |store, host, account| {
                    let plants = host.age_garden(store, actor, id, params.hours)?;
                    let plants = u32::try_from(plants).unwrap_or(u32::MAX);
                    Ok(GardenAged { account, plants })
                })
            }
            Request::CraftingSkill(params) => {
                let id = self.account_id(params.account).await?;
                let (value, name) = profession_named(&params.profession).ok_or_else(|| {
                    let named = &params.profession;
                    AdminError::invalid_params(format!("no profession is called {named:?}"))
                })?;
                let skill = params.skill;
                account_report!(self, id, |store, host, account| {
                    let online = host.set_crafting_skill(store, actor, id, (value, skill))?;
                    Ok(SkillSet {
                        account,
                        online,
                        profession: name.to_owned(),
                        skill,
                    })
                })
            }
            Request::TradeList => {
                let mut posts = Vec::new();
                for host in self.shared.worlds.hosts() {
                    let report = |_: &mut Store, host: &mut WorldHost| {
                        Ok(host.trades_report(std::time::Instant::now()))
                    };
                    posts.extend(Self::run_on(host, report).await?);
                }
                to_result(&posts)
            }
            Request::MarketList(params) => {
                let account = match params.account {
                    Some(account) => Some(self.account_id(account).await?),
                    None => None,
                };
                let shown = params.state;
                let state = shown.map(|state| match state {
                    ListingStateName::Open | ListingStateName::Expired => ListingState::Open,
                    ListingStateName::Sold => ListingState::Sold,
                    ListingStateName::Revoked => ListingState::Revoked,
                });
                let filter = ListFilter { account, state };
                let listings = self
                    .store(move |store| Ok(store.market().all(&filter)?))
                    .await?;
                let now = wall_ms();
                let reports = listings.iter().map(|listing| listing_report(listing, now));
                let reports = reports.filter(|report| shown.is_none_or(|s| report.state == s));
                to_result(&reports.collect::<Vec<_>>())
            }
            Request::MarketCancel(params) => {
                let id = params.listing;
                let listing = self
                    .store(move |store| Ok(store.market().admin_cancel(actor, &id)?))
                    .await?;
                info!(account = %listing.seller, "an admin revoked a listing");
                // The seller's slots show it revoked at once where its player is; else at its
                // next entry.
                let seller = listing.seller;
                let told = match self.shared.worlds.of_account(seller) {
                    Some((_, instance)) => {
                        let tell = move |store: &mut Store, host: &mut WorldHost| {
                            Ok(host.listings_changed(store, seller))
                        };
                        Self::run_on(instance.host.clone(), tell).await?
                    }
                    None => false,
                };
                to_result(&ListingCancelled {
                    listing: listing_report(&listing, wall_ms()),
                    told,
                })
            }
        }
    }

    /// `cornerstone.import`: the file's text read and checked here, its build made in the
    /// install's terms, then saved as a new revision of the slot (`Registry::import_cornerstone`,
    /// which refuses while that slot's cornerstone stands), audited with the file's name.
    async fn import_cornerstone(
        &self,
        actor: Actor,
        params: libretrv_admin::CornerstoneImportParams,
    ) -> Result<Value, AdminError> {
        let id = self.account_id(params.account).await?;
        let file = CornerstoneFile::read(&params.text).map_err(|error| {
            AdminError::invalid_params(format!("not a {CORNERSTONE_FORMAT} file: {error}"))
        })?;
        let report = self
            .for_account(id, move |store, host| {
                let account = existing(store, id)?;
                let build = file
                    .build(host.registry().content())
                    .map_err(|error| JobError::Refused(error.to_string()))?;
                let note = format!("from {}", params.name);
                let (slot, revision) =
                    host.import_cornerstone(store, actor, id, params.slot, &build, &note)?;
                let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
                Ok(CornerstoneImported {
                    account: label(&account),
                    slot,
                    revision,
                    cells: count(build.voxels.len()),
                    stand_ins: count(build.stand_ins),
                    farthest_colour: build.farthest_colour.round() as u32,
                    fixtures: count(build.fixtures.len()),
                    items_found: count(build.items_found),
                })
            })
            .await?;
        to_result(&report)
    }

    /// The local id and label of the existing account `account` names.
    async fn online_account(
        &self,
        account: AccountRef,
    ) -> Result<(AccountId, AccountLabel), AdminError> {
        let id = self.account_id(account).await?;
        let account = self.store(move |store| existing(store, id)).await?;
        Ok((id, label(&account)))
    }

    /// `mob.spawn`: as the account's player's `!spawn` ([`crate::chat::spawn_mobs`]), audited.
    async fn mob_spawn(
        &self,
        actor: Actor,
        params: libretrv_admin::MobSpawnParams,
    ) -> Result<Value, AdminError> {
        let data = &self.shared.world_content.get().data;
        let mob = data.find(params.mob.as_str()).ok_or_else(|| {
            AdminError::not_found(format!(
                "no mob is called {:?}; mob.list names them",
                params.mob.as_str()
            ))
        })?;
        let name = data.mob(mob).name.clone();
        let (id, account) = self.online_account(params.account).await?;
        let count = usize::try_from(params.count).unwrap_or(usize::MAX);
        let role = match params.role.unwrap_or_default() {
            libretrv_admin::MobRole::Normal => libretrv_world::mobs::MobRole::Normal,
            libretrv_admin::MobRole::Wave => libretrv_world::mobs::MobRole::Wave,
            libretrv_admin::MobRole::MiniBoss => libretrv_world::mobs::MobRole::MiniBoss,
            libretrv_admin::MobRole::Boss => libretrv_world::mobs::MobRole::Boss,
            libretrv_admin::MobRole::DungeonBoss => libretrv_world::mobs::MobRole::DungeonBoss,
            libretrv_admin::MobRole::WorldBoss => libretrv_world::mobs::MobRole::WorldBoss,
            libretrv_admin::MobRole::Clone => libretrv_world::mobs::MobRole::Clone,
        };
        let spawned = crate::chat::spawn_mobs(&self.shared, id, mob, count, role)
            .await
            .map_err(|failure| spawn_failure(id, &name, failure))?;
        let note = format!(
            "mob:{name} count:{} world:{}",
            spawned.placed, spawned.world.0
        );
        self.audit_account(actor, "mob.spawn", id, note).await;
        to_result(&libretrv_admin::results::MobSpawnReport {
            account,
            world: admin_world(spawned.world),
            mob: name,
            spawned: u32::try_from(spawned.placed).unwrap_or(u32::MAX),
            shown_to: u32::try_from(spawned.told).unwrap_or(u32::MAX),
        })
    }

    /// `mob.titan`: as the account's player's `!titan` ([`crate::chat::spawn_titan`]), audited.
    async fn mob_titan(
        &self,
        actor: Actor,
        params: libretrv_admin::MobTitanParams,
    ) -> Result<Value, AdminError> {
        let floor = usize::from(params.floor);
        let tower = libretrv_world::tower::TowerData::builtin();
        let titan = floor.checked_sub(1).and_then(|at| tower.floors.get(at));
        let titan = titan.ok_or_else(|| {
            AdminError::not_found(format!(
                "the Shadow Tower has {} floors",
                tower.floors.len()
            ))
        })?;
        let data = &self.shared.world_content.get().data;
        let named = data.by_prefab(&titan.titan);
        let name = named.map_or_else(|| titan.titan.clone(), |id| data.mob(id).name.clone());
        let (id, account) = self.online_account(params.account).await?;
        let spawned = crate::chat::spawn_titan(&self.shared, id, floor, params.difficulty, 100)
            .await
            .map_err(|failure| spawn_failure(id, &name, failure))?;
        let note = format!(
            "mob:{name} floor:{floor} difficulty:{} world:{}",
            params.difficulty, spawned.world.0
        );
        self.audit_account(actor, "mob.titan", id, note).await;
        to_result(&libretrv_admin::results::MobSpawnReport {
            account,
            world: admin_world(spawned.world),
            mob: name,
            spawned: u32::try_from(spawned.placed).unwrap_or(u32::MAX),
            shown_to: u32::try_from(spawned.told).unwrap_or(u32::MAX),
        })
    }

    /// `mob.despawn`: as the account's player's `!despawn`, audited.
    async fn mob_despawn(&self, actor: Actor, account: AccountRef) -> Result<Value, AdminError> {
        let (id, account) = self.online_account(account).await?;
        let removed = self
            .for_account(id, move |_, host| Ok(host.despawn_objects(id)))
            .await?
            .map_err(|refusal| object_refusal(id, refusal))?;
        self.audit_account(actor, "mob.despawn", id, format!("removed:{removed}"))
            .await;
        to_result(&libretrv_admin::results::MobDespawnReport {
            account,
            removed: u32::try_from(removed).unwrap_or(u32::MAX),
        })
    }

    /// `mob.kill`: the live mobs near the account's player, or a dungeon's bosses alone, killed
    /// as its hits would ([`libretrv_world::Registry::kill_mobs`]), audited.
    async fn mob_kill(
        &self,
        actor: Actor,
        params: libretrv_admin::MobKillParams,
    ) -> Result<Value, AdminError> {
        let reach = params.reach.unwrap_or(libretrv_admin::MOB_KILL_REACH);
        if !(reach.is_finite() && reach > 0.0) {
            return Err(AdminError::invalid_params(
                "reach must be a positive number of blocks",
            ));
        }
        let (id, account) = self.online_account(params.account).await?;
        let bosses = params.bosses;
        let (world, killed) = self
            .for_account(id, move |_, host| Ok(host.kill_mobs(id, reach, bosses)))
            .await?
            .map_err(|refusal| object_refusal(id, refusal))?;
        let note = format!("killed:{} bosses:{bosses} world:{}", killed.len(), world.0);
        self.audit_account(actor, "mob.kill", id, note).await;
        let killed = killed
            .into_iter()
            .map(|mob| libretrv_admin::results::KilledMob {
                entity: mob.entity.0,
                prefab: mob.prefab,
                boss: mob.boss,
                position: mob.position,
            });
        to_result(&libretrv_admin::results::MobKillReport {
            account,
            world: admin_world(world),
            killed: killed.collect(),
        })
    }

    /// `tower.run`: the account's player into a run of a kit's room then its floor's Pinnacle
    /// (`crate::tower::sweep_run`), audited.
    async fn tower_run(
        &self,
        actor: Actor,
        params: libretrv_admin::TowerRunParams,
    ) -> Result<Value, AdminError> {
        let (id, account) = self.online_account(params.account).await?;
        let difficulty = crate::chat::tower_difficulty(params.difficulty);
        let floor = usize::from(params.floor);
        let kit = params.kit.clone();
        let (world, rooms) =
            crate::tower::sweep_run(&self.shared, id, kit, floor, difficulty, params.seed)
                .await
                .map_err(AdminError::invalid_state)?;
        let note = format!(
            "kit:{} floor:{floor} difficulty:{} seed:{} world:{}",
            params.kit, params.difficulty, params.seed, world.0
        );
        self.audit_account(actor, "tower.run", id, note).await;
        to_result(&libretrv_admin::results::TowerRunReport {
            account,
            world: admin_world(world),
            rooms,
        })
    }

    /// Writes the audit row of a change to account `id`'s world, logging a failure (as
    /// `world.tp` does).
    async fn audit_account(&self, actor: Actor, action: &'static str, id: AccountId, note: String) {
        let target = format!("account:{}", id.0);
        let written = self
            .store(move |store| Ok(audit(store, actor, action, &target, &note)?))
            .await;
        if let Err(error) = written {
            error!(
                action,
                code = error.code,
                "the audit row of an admin change could not be written"
            );
        }
    }

    /// `account.reset_profile`: refused while the account has a session (a login, a player in a
    /// world or a puppet). Its in-memory state could be written back over the wipe. The world
    /// host's check and the wipe run in one job on the store thread, where players join.
    async fn reset_profile(
        &self,
        actor: Actor,
        id: AccountId,
    ) -> Result<ProfileResetReport, AdminError> {
        let online = || {
            AdminError::invalid_state(format!(
                "account #{id} is online; reset its profile once it has logged out (or `trvctl \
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
            .for_account(id, move |store, host| {
                if host.session_of_account(id).is_some() {
                    return Ok(None);
                }
                let account = store
                    .accounts()
                    .get(id)?
                    .ok_or(StoreError::AccountNotFound(id))?;
                // Changes a failed write left unsaved must not come back over the wipe: a leave
                // hands them, with the seat, to this host (`world::host::unsaved`).
                host.discard_unsaved(id);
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
                ("wallets", report.wallets),
                ("account_entitlements", report.entitlements),
                ("claims", report.claims),
                ("player_metrics", report.metrics),
                ("board_scores", report.board_scores),
                ("market_listings", report.listings),
                ("titles", report.titles),
            ]
            .into_iter()
            .map(|(table, rows)| (table.to_owned(), rows))
            .collect(),
        })
    }

    async fn add_puppet(
        &self,
        actor: Actor,
        params: libretrv_admin::PuppetAddParams,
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
        to_result(&report)
    }

    /// `bench.set` ([`crate::world::bench`]).
    async fn set_bench(
        &self,
        actor: Actor,
        params: libretrv_admin::BenchSetParams,
    ) -> Result<Value, AdminError> {
        let world = match params.world {
            Some(world) => Some(
                self.store(move |store| Ok(resolve_world(store, &world)?.id))
                    .await?,
            ),
            None => None,
        };
        let ask = crate::world::bench::Ask {
            players: params.players,
            world,
            activity: params.activity,
            hidden: params.hidden,
            minutes: params.minutes,
            at: None,
        };
        let status = self.shared.bench.set(&self.shared, ask).await;
        let status = status.map_err(AdminError::invalid_state)?;
        self.audit_bench(actor, "bench.set", &status).await;
        to_result(&status)
    }

    /// Writes the audit row of a change to the load test, after it, as [`Backend::audit_puppet`].
    async fn audit_bench(
        &self,
        actor: Actor,
        action: &'static str,
        status: &libretrv_admin::BenchStatus,
    ) {
        let target = format!("world:{}", status.world.map_or(0, |world| world.0));
        let note = format!("players:{} {}", status.wanted, status.activity);
        let written = self
            .store(move |store| Ok(audit(store, actor, action, &target, &note)?))
            .await;
        if let Err(error) = written {
            error!(
                action,
                code = error.code,
                "the audit row of a load test could not be written"
            );
        }
    }

    /// Writes the audit row of a change to puppet `puppet`, after the change: a puppet lives in
    /// memory, so the two cannot share a transaction. A failure is logged and leaves the change in
    /// place, so the admin is still told what trvd now runs.
    async fn audit_puppet(&self, actor: Actor, action: &'static str, puppet: u32, note: String) {
        let target = format!("puppet:{puppet}");
        let written = self
            .store(move |store| Ok(audit(store, actor, action, &target, &note)?))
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
        params: libretrv_admin::WorldCreateParams,
    ) -> Result<Value, AdminError> {
        let worlds = &self.shared.worlds;
        let _creating = worlds.creation_lock().lock().await;
        // A world of a tier takes its tier's name (libretrv_admin::Request::validate checked that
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
        let (slot, bound) = worlds
            .bind_next()
            .await
            .ok_or_else(|| {
                AdminError::invalid_state("every port from world.port_base to 65535 is in use")
            })?
            .map_err(|error| {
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
        // Made on the thread that will run it (`crate::world_threads`).
        let (hosted, thread) = self
            .shared
            .threads
            .make(&self.shared.store, move |store, host| match tier {
                // A world of a tier takes the seed's low 32 bits (libretrv_world::worlds::TierWorld).
                Some(tier) => host.create_tier_world(
                    store,
                    actor,
                    tier,
                    Some(u32::try_from(seed & u64::from(u32::MAX)).unwrap_or_default()),
                ),
                None => host.create_world(store, actor, &name, kind, Some(seed_in(seed))),
            })
            .await
            .map_err(|error| match error {
                crate::world_threads::MakeError::World(error) => JobError::from(error).into_admin(),
                thread @ crate::world_threads::MakeError::Thread(_) => {
                    AdminError::internal(thread.to_string())
                }
            })?;
        let world = hosted.world.clone();
        let Some(spawn) = hosted.spawn else {
            thread.shutdown().await;
            return Err(AdminError::internal(
                "the world was created but cannot be loaded; see trvd's log",
            ));
        };
        let instance = worlds.start(&self.shared, hosted, spawn, slot, bound, thread);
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
    /// ([`crate::server::Shared::assign`]); in memory until trvd restarts, audited as
    /// `world.assign` naming the account and the world by their local ids.
    async fn assign_world(
        &self,
        actor: Actor,
        params: libretrv_admin::WorldAssignParams,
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
                // A club's world, or one stopped idle, is served on demand by the login
                // (`crate::server::Shared::assigned`).
                if let Some(refusal) = self.unserved(world) {
                    return Err(AdminError::invalid_state(refusal));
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
        let target = format!("account:{}", account.0);
        let written = self
            .store(move |store| Ok(audit(store, actor, "world.assign", &target, &note)?))
            .await;
        if let Err(error) = written {
            error!(
                code = error.code,
                "the audit row of a world assignment could not be written"
            );
        }
        to_result(&libretrv_admin::results::WorldAssignment {
            account: admin_account(account),
            world: summary,
        })
    }
}

/// How long an admin's `world.tp` waits for the client to load its world ([`wait_loaded`]).
pub(crate) const TP_LOAD_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// Waits until `session`'s client has loaded its world ([`crate::sessions::Session::set_loaded`]),
/// at most [`TP_LOAD_WAIT`]; `false` when it has not by then or the session ended.
async fn wait_loaded(session: &crate::sessions::Session) -> bool {
    let deadline = tokio::time::Instant::now() + TP_LOAD_WAIT;
    while !session.is_loaded() {
        if session.phase() == crate::sessions::Phase::Ended
            || tokio::time::Instant::now() >= deadline
        {
            return false;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    true
}

impl Backend {
    /// The served instance of `hosted`'s world takes its new entry and spawn (an admin's
    /// `world.regen` or `world.dungeon_place`): the players who enter next get them.
    fn remake_served(&self, hosted: &crate::world::host::HostedWorld) {
        let Some(spawn) = hosted.spawn else {
            return;
        };
        if let Some(instance) = self
            .shared
            .worlds
            .all()
            .into_iter()
            .find(|instance| instance.world.id == hosted.world.id)
        {
            instance.remake(
                &self.shared,
                &hosted.world,
                spawn,
                hosted.dungeon_map.as_deref(),
            );
        }
    }
}

impl Backend {
    /// `world.regen`: an adventure world with no player in it made anew from the seed given, or
    /// one drawn ([`WorldHost::regen_world`]); audited by the store as `world.regenerate`.
    async fn world_regen(
        &self,
        actor: Actor,
        params: libretrv_admin::WorldRegenParams,
    ) -> Result<Value, AdminError> {
        let seed = match params.seed {
            Some(seed) => u32::try_from(seed).map_err(|_| {
                AdminError::invalid_params(format!("seed must be at most {}", u32::MAX))
            })?,
            None => {
                let mut bytes = [0u8; 4];
                fill_random(&mut bytes).map_err(|_| AdminError::internal("no random seed"))?;
                u32::from_le_bytes(bytes)
            }
        };
        let (hosted, discarded, old_seed, summary) = self
            .on_world(params.world.clone(), move |store, host| {
                let world = resolve_world(store, &params.world)?;
                let old_seed = world.seed.unwrap_or_default();
                let (hosted, discarded) = host.regen_world(store, actor, world.id, seed)?;
                let summary = summary_on_host(store, host, &hosted.world)?
                    .ok_or_else(|| JobError::Refused("not a listed world".into()))?;
                Ok((hosted, discarded, old_seed, summary))
            })
            .await?;
        self.remake_served(&hosted);
        info!(world = %hosted.world.id, "world made anew by an admin");
        to_result(&libretrv_admin::results::WorldRegenReport {
            world: summary,
            old_seed: old_seed.cast_unsigned(),
            edits_discarded: u64::try_from(discarded).unwrap_or(u64::MAX),
            players: 0,
        })
    }
}

impl Backend {
    /// `world.tp`: `account`'s player, in a world, goes to the world named: within its own world
    /// a `TeleportTo` the point, to another a world change ([`crate::travel`]); audited as
    /// `world.tp`.
    async fn world_tp(
        &self,
        actor: Actor,
        params: libretrv_admin::WorldTpParams,
    ) -> Result<Value, AdminError> {
        let (account, world) = self
            .store(move |store| {
                let account = resolve_account(store, &params.account)?;
                Ok((account, resolve_world(store, &params.world)?))
            })
            .await?;
        let instance = self.shared.worlds.get(world.id);
        // A club's world, or one stopped idle, is served on demand by the world change.
        if let Some(refusal) = self.unserved(&world) {
            return Err(AdminError::invalid_state(refusal));
        }
        let session = self.shared.registry.in_world(account).ok_or_else(|| {
            AdminError::invalid_state(format!("account #{} is not in a world", account.0))
        })?;
        // A world change while the client still loads its world made it quit: wait for it.
        if !wait_loaded(&session).await {
            return Err(AdminError::invalid_state(format!(
                "account #{} is still loading its world; try again when it is in",
                account.0
            )));
        }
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
            let spawn = instance
                .as_ref()
                .map_or([0; 3], |instance| instance.spawn());
            let at = position.unwrap_or_else(|| {
                let [x, y, z] = spawn.map(|v| v as f32);
                [x + 0.5, y, z + 0.5]
            });
            let told = self
                .for_account(account, move |_, host| Ok(host.teleport(account, at)))
                .await?;
            if !told {
                return Err(AdminError::invalid_state(format!(
                    "account #{} is not in a world",
                    account.0
                )));
            }
        }
        let note = format!("world:{}", world.id.0);
        let target = format!("account:{}", account.0);
        let written = self
            .store(move |store| Ok(audit(store, actor, "world.tp", &target, &note)?))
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
        to_result(&libretrv_admin::results::WorldTravel {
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
        peer: libretrv_admin::Actor,
        request: Request,
    ) -> Result<Value, AdminError> {
        self.dispatch(actor(peer), request).await
    }
}

/// `progression.show`'s report of `account`'s `systems`.
fn progression_report(
    account: libretrv_admin::results::AccountLabel,
    online: bool,
    systems: std::collections::BTreeMap<String, libretrv_world::progression::Status>,
) -> libretrv_admin::results::ProgressionReport {
    let shown = systems.into_iter().map(|(system, status)| {
        libretrv_admin::results::ProgressionStatusShown {
            system,
            claims_paid: status.upgrade_claims.len() + status.unlock_claims.len(),
            upgrades: status.upgrades,
            unlocked: status.unlocked,
        }
    });
    libretrv_admin::results::ProgressionReport {
        account,
        online,
        systems: shown.collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(gone.message, "trvd is shutting down");
    }

    #[test]
    fn refusal_is_not_internal() {
        // world.regen of a world a player is in: a refusal, with the reason.
        let busy = world_error(WorldError::WorldBusy {
            world: WorldId(2),
            players: 1,
        });
        assert_eq!(busy.code, AdminError::INVALID_STATE);
        assert_eq!(
            busy.message,
            "world #2 still has 1 player(s); move them out first (world tp)"
        );
        // Refusals, not internal errors.
        for (error, code) in [
            (
                WorldError::UnknownWorldName("x".into()),
                AdminError::NOT_FOUND,
            ),
            (
                WorldError::AlreadyInWorld(WorldId(4)),
                AdminError::INVALID_STATE,
            ),
            (
                WorldError::InvalidPosition(WorldId(4)),
                AdminError::INVALID_PARAMS,
            ),
            (
                WorldError::Store(StoreError::ObjectCellTaken {
                    world: WorldId(4),
                    pos: [1, 2, 3],
                }),
                AdminError::INVALID_STATE,
            ),
        ] {
            let message = error.to_string();
            let answer = world_error(error);
            assert_eq!((answer.code, answer.message), (code, message));
        }
        // A failure of trvd's own stays internal, and its detail stays in the log.
        let broken = world_error(WorldError::Store(StoreError::Corrupt("row 7".into())));
        assert_eq!(broken.code, AdminError::INTERNAL);
        assert!(!broken.message.contains("row 7"));
        let broken = world_error(WorldError::EntityIdsExhausted(WorldId(2)));
        assert_eq!(broken.code, AdminError::INTERNAL);
    }

    #[test]
    fn puppet_audit_omits_name() {
        let status = PuppetStatus {
            id: 2,
            account: libretrv_admin::AccountId(3),
            entity: 70_001,
            world: libretrv_admin::WorldId(1),
            visible: false,
            position: [10.5, 64.0, -3.25],
            yaw_degrees: 90.0,
            mode: "fighting".to_owned(),
            health_percent: Some(87.5),
            hits_dealt: 12,
            damage_dealt: 340,
            kills: 2,
            hits_taken: 5,
            energy: None,
            mobs: Vec::new(),
            received: Vec::new(),
            note: Some("hit #4242".to_owned()),
        };
        assert_eq!(puppet_audit_note(&status), "account:3 world:1");
        let visible = PuppetStatus {
            visible: true,
            ..status
        };
        assert_eq!(puppet_audit_note(&visible), "account:3 world:1 visible");
    }
}

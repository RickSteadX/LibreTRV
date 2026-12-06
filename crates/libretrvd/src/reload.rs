//! `server.reload` (`trvctl server reload`, and SIGHUP): trvd.yaml and the world data files read
//! again without a restart, and a patched client let in. Ours throughout.
//!
//! - trvd.yaml is read and checked whole; one that does not load changes nothing. Of its keys that
//!   changed, `LIVE`'s take effect at once; every other is reported as taking a restart, at each
//!   reload until one.
//! - The data files of `world.data_dir` ([`Data::FILES`], the built-in one for each it lacks) are
//!   read again. When one changed, all are parsed together, and they must keep the running roster
//!   of mobs (names and prefabs, in order: the mob ids every world and spawn layer holds). The new
//!   data goes to trvd's own reads, to the registry of every host and to the recipe of the world
//!   threads made from now on; a running world keeps the data it was made with until it ends.
//!   What the install's tables took from the data at start (the flask cooldowns, the prefabs the
//!   worlds load) stays until a restart.
//! - The client build: the install is fingerprinted again, and a new build gets its protocol
//!   profile, its version check and its framing keys for the connections made from now on; the
//!   admins online are told. The install's content stays as it was loaded: it takes a restart.
//!   `serve` looks at the install's manifest every `PATCH_CHECK` as well.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use libretrv_admin::operations::ReloadReport;
use libretrv_content::fingerprint::BuildFingerprint;
use libretrv_store::AccountId;
use libretrv_world::WorldContent;
use libretrv_world::data::Data;
use serde_norway::Value;
use tracing::{info, warn};

use crate::config::Config;
use crate::server::Shared;
use crate::store_actor::WorldHandle;
use crate::world::host::WorldHost;

/// trvd.yaml's keys a reload applies at once (ours); every other takes a restart.
pub(crate) const LIVE: [&str; 5] = [
    "access.allowed_cidrs",
    "admin.chat_accounts",
    "store.item_log_days",
    "world.chaos_forge_event",
    "world.data_dir",
];

/// How often [`serve`] reads the install's manifest for a patch (ours).
pub(crate) const PATCH_CHECK: Duration = Duration::from_secs(60);

/// A value a reload may swap; readers take the one current.
pub(crate) struct Live<T>(Arc<RwLock<Arc<T>>>);

impl<T> Clone for Live<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> Live<T> {
    pub(crate) fn new(value: T) -> Self {
        Self::shared(Arc::new(value))
    }

    pub(crate) fn shared(value: Arc<T>) -> Self {
        Self(Arc::new(RwLock::new(value)))
    }

    /// The value now.
    pub(crate) fn get(&self) -> Arc<T> {
        Arc::clone(&self.0.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// The value from now on.
    pub(crate) fn set(&self, value: Arc<T>) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = value;
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for Live<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.get().fmt(f)
    }
}

/// The client build trvd lets in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Build {
    /// The install's manifest version.
    pub manifest: String,
    /// The digest of its executable.
    pub exe: String,
    /// The protocol profile's build.
    pub profile: String,
}

impl Build {
    /// The build of `fingerprint`, served with the profile of `profile`.
    #[must_use]
    pub fn of(fingerprint: &BuildFingerprint, profile: &str) -> Self {
        Self {
            manifest: fingerprint.manifest_version.clone(),
            exe: fingerprint.exe_sha256.to_string(),
            profile: profile.to_owned(),
        }
    }
}

/// trvd.yaml as trvd was started from it ([`crate::ServerBuilder::reload_from`]).
pub struct ConfigSource {
    /// The file.
    pub path: PathBuf,
    /// What it held at start.
    pub config: Config,
    /// The client build let in at start.
    pub build: Build,
}

/// What a reload reads again, and the live settings it keeps.
pub(crate) struct Reloader {
    path: Option<PathBuf>,
    state: tokio::sync::Mutex<State>,
    /// `store.item_log_days` (`crate::operations`).
    pub(crate) item_log_days: AtomicU32,
}

struct State {
    /// trvd.yaml as trvd runs it: its keys at start, the live ones as the last reload set them.
    applied: Option<(Config, Value)>,
    /// `world.data_dir` as trvd runs it.
    data_dir: Option<PathBuf>,
    /// The texts the running data was read from, by file.
    texts: BTreeMap<&'static str, String>,
    build: Option<Build>,
}

impl Reloader {
    /// Of trvd started from `source` (none in tests), its data read from `data_dir`'s `texts`.
    pub(crate) fn new(
        source: Option<ConfigSource>,
        data_dir: Option<PathBuf>,
        texts: BTreeMap<&'static str, String>,
        item_log_days: u32,
    ) -> Self {
        let (path, applied, build) = match source {
            Some(source) => {
                let value = std::fs::read_to_string(&source.path)
                    .ok()
                    .and_then(|text| serde_norway::from_str(&text).ok())
                    .unwrap_or(Value::Null);
                (
                    Some(source.path),
                    Some((source.config, value)),
                    Some(source.build),
                )
            }
            None => (None, None, None),
        };
        Self {
            path,
            state: tokio::sync::Mutex::new(State {
                applied,
                data_dir,
                texts,
                build,
            }),
            item_log_days: AtomicU32::new(item_log_days),
        }
    }

    /// Whether trvd was started from a configuration file, which [`serve`] watches.
    pub(crate) fn has_file(&self) -> bool {
        self.path.is_some()
    }
}

/// The texts of [`Data::FILES`] in `dir`, the built-in one for each it lacks (all without one).
///
/// # Errors
///
/// A file that cannot be read, named.
pub(crate) fn read_texts(dir: Option<&Path>) -> Result<BTreeMap<&'static str, String>, String> {
    let mut texts = BTreeMap::new();
    for file in Data::FILES {
        let builtin = || Data::builtin_text(file).unwrap_or_default().to_owned();
        let text = match dir.map(|dir| dir.join(file)) {
            Some(path) if path.exists() => std::fs::read_to_string(&path)
                .map_err(|error| format!("{}: {error}", path.display()))?,
            _ => builtin(),
        };
        texts.insert(file, text);
    }
    Ok(texts)
}

/// The data of `texts`, which must keep `running`'s roster of mobs.
fn parse(texts: &BTreeMap<&'static str, String>, running: &Data) -> Result<Data, String> {
    let data = Data::parse_files(&|file| texts.get(file).map_or("", String::as_str))
        .map_err(|error| format!("world data: {error}"))?;
    let roster = |data: &Data| -> Vec<(String, String)> {
        data.roster()
            .map(|(_, mob)| (mob.name.clone(), mob.prefab.to_string()))
            .collect()
    };
    if roster(&data) != roster(running) {
        return Err(
            "mobs.yaml: its roster of mobs (their names and prefabs, in order) is not the \
                    running one; a new roster takes a restart"
                .into(),
        );
    }
    Ok(data)
}

/// `content` with `data`, and the mob kinds built from it.
fn with_data(content: &WorldContent, data: Data) -> WorldContent {
    let mut next = content.clone();
    next.mob_kinds = libretrv_world::mobs::MobKind::all(
        &data,
        &next.prefabs,
        &next.attacks,
        &next.swings,
        &next.keys,
        &next.shots,
    );
    next.data = Arc::new(data);
    next
}

/// `content` with the data of `dir` at start, and the texts it was read from.
///
/// # Errors
///
/// A file that cannot be read or parsed, or a roster of mobs that is not the built-in one.
pub(crate) fn data_at_start(
    content: Arc<WorldContent>,
    dir: Option<&Path>,
) -> Result<(Arc<WorldContent>, BTreeMap<&'static str, String>), String> {
    let texts = read_texts(dir)?;
    let builtin = read_texts(None)?;
    if texts == builtin {
        return Ok((content, texts));
    }
    let data = parse(&texts, &content.data)?;
    Ok((Arc::new(with_data(&content, data)), texts))
}

/// Every host: the store thread's, and each world thread's while worlds have threads.
fn hosts(shared: &Shared) -> Vec<WorldHandle> {
    let mut hosts: Vec<WorldHandle> = vec![shared.store.clone().into()];
    if shared.threads.threaded() {
        hosts.extend(shared.worlds.hosts());
    }
    hosts
}

/// Runs `job` on every host; a thread gone meanwhile had no world left to change.
async fn on_hosts<F>(shared: &Shared, job: F)
where
    F: Fn(&mut WorldHost) + Clone + Send + 'static,
{
    for host in hosts(shared) {
        let job = job.clone();
        let _gone = host.call_world(move |_, host| job(host)).await;
    }
}

/// trvd.yaml's keys, `section.key`, whose values differ between `old` and `new`, in order.
fn changed_keys(old: &Value, new: &Value) -> Vec<String> {
    let flat = |value: &Value| -> BTreeMap<String, Value> {
        let mut flat = BTreeMap::new();
        let Some(sections) = value.as_mapping() else {
            return flat;
        };
        for (section, body) in sections {
            let section = section.as_str().unwrap_or_default();
            match body.as_mapping() {
                Some(keys) => {
                    for (key, value) in keys {
                        let key = key.as_str().unwrap_or_default();
                        flat.insert(format!("{section}.{key}"), value.clone());
                    }
                }
                None => {
                    flat.insert(section.to_owned(), body.clone());
                }
            }
        }
        flat
    };
    let (old, new) = (flat(old), flat(new));
    let mut keys: Vec<String> = old
        .keys()
        .chain(new.keys())
        .filter(|key| old.get(*key) != new.get(*key))
        .cloned()
        .collect();
    keys.sort();
    keys.dedup();
    keys
}

/// `key`'s value in `from` written into `into` (taken out where `from` lacks it).
fn copy_key(into: &mut Value, from: &Value, key: &str) {
    let Some((section, name)) = key.split_once('.') else {
        return;
    };
    let value = from.get(section).and_then(|body| body.get(name)).cloned();
    if !into.is_mapping() {
        *into = Value::Mapping(serde_norway::Mapping::new());
    }
    let Some(sections) = into.as_mapping_mut() else {
        return;
    };
    let body = sections
        .entry(Value::from(section))
        .or_insert_with(|| Value::Mapping(serde_norway::Mapping::new()));
    if let Some(body) = body.as_mapping_mut() {
        match value {
            Some(value) => {
                body.insert(Value::from(name), value);
            }
            None => {
                body.remove(name);
            }
        }
    }
}

/// The build of the install `config` names, when it is not `running`: with its framing keys
/// and version check.
fn patched(
    config: &Config,
    running: Option<&Build>,
) -> Result<Option<(Build, libretrv_frame::FramingKeys, String)>, String> {
    let fingerprint = crate::startup::fingerprint(config).map_err(|error| error.to_string())?;
    if running.is_some_and(|build| {
        build.manifest == fingerprint.manifest_version
            && build.exe == fingerprint.exe_sha256.to_string()
    }) {
        return Ok(None);
    }
    let profile =
        crate::startup::select_profile(config, &fingerprint).map_err(|error| error.to_string())?;
    let (keys, _) =
        crate::startup::load_keys(config, &profile).map_err(|error| error.to_string())?;
    let build = Build::of(&fingerprint, &profile.build);
    Ok(Some((build, keys, profile.version_check.value)))
}

/// Lets `build` in from now on.
fn let_in(
    shared: &Shared,
    state: &mut State,
    (build, keys, version_check): (Build, libretrv_frame::FramingKeys, String),
) {
    shared.conn.keys.set(Arc::new(keys));
    shared.version_check.set(Arc::new(version_check));
    info!(
        build = %build.manifest,
        profile = %build.profile,
        "a patched client build is let in from now on"
    );
    crate::moderation::tell_admins(
        shared,
        &format!(
            "The client build {} is let in from now on; its new content takes a restart.",
            build.manifest
        ),
    );
    state.build = Some(build);
}

/// Reads trvd.yaml, the data files and the install again and applies what may change live.
///
/// # Errors
///
/// Why nothing changed: trvd.yaml does not load, a data file cannot be read or parsed, or its
/// roster of mobs is not the running one.
pub(crate) async fn reload(shared: &Shared) -> Result<ReloadReport, String> {
    let reloader = &shared.reload;
    let mut state = reloader.state.lock().await;
    let mut report = ReloadReport::default();

    // All read and checked before anything changes.
    let config = match (&reloader.path, &state.applied) {
        (Some(path), Some((_, applied))) => {
            let text = std::fs::read_to_string(path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            let config = Config::parse(&text, path).map_err(|error| error.to_string())?;
            let value: Value = serde_norway::from_str(&text).map_err(|error| error.to_string())?;
            let changed = changed_keys(applied, &value);
            let (live, restart): (Vec<String>, Vec<String>) = changed
                .into_iter()
                .partition(|key| LIVE.contains(&key.as_str()));
            report.applied = live;
            report.restart = restart;
            Some((config, value))
        }
        _ => {
            report
                .notes
                .push("trvd was started without a configuration file: trvd.yaml not read".into());
            None
        }
    };
    let data_dir = match &config {
        Some((config, _)) => config.world.data_dir.clone(),
        None => state.data_dir.clone(),
    };
    let texts = read_texts(data_dir.as_deref())?;
    let changed: Vec<&'static str> = Data::FILES
        .into_iter()
        .filter(|file| texts.get(file) != state.texts.get(file))
        .collect();
    let content = if changed.is_empty() {
        None
    } else {
        let running = shared.world_content.get();
        let data = parse(&texts, &running.data)?;
        Some(Arc::new(with_data(&running, data)))
    };
    let install = config
        .as_ref()
        .map(|(config, _)| config.clone())
        .or_else(|| state.applied.as_ref().map(|(config, _)| config.clone()));
    let running = state.build.clone();
    let build = match install {
        Some(install) => tokio::task::spawn_blocking(move || patched(&install, running.as_ref()))
            .await
            .map_err(|error| error.to_string())?,
        None => Ok(None),
    };

    if let Some((config, value)) = config {
        apply_config(shared, &mut state, &config, &value, &report.applied).await;
    }
    state.data_dir = data_dir;
    if let Some(content) = content {
        shared.world_content.set(Arc::clone(&content));
        shared
            .threads
            .edit_recipe(|recipe| recipe.content = Arc::clone(&content));
        if shared.mobs.is_some() {
            // The mobs' births read their stats from the catalog's data (`!spawn`, the spawner).
            let catalog = Arc::new(crate::world::content::MobCatalog::of(
                &content.prefabs,
                &content.data,
            ));
            let recipe = Arc::clone(&catalog);
            shared.threads.edit_recipe(move |r| r.mobs = Some(recipe));
            on_hosts(shared, move |host| host.set_mobs(Arc::clone(&catalog))).await;
        }
        on_hosts(shared, move |host| host.set_content(Arc::clone(&content))).await;
        state.texts = texts;
        report.data_files = changed.iter().map(|file| (*file).to_owned()).collect();
        report.worlds_kept = u64::try_from(shared.worlds.all().len()).unwrap_or(u64::MAX);
        info!(files = ?changed, "world data read again for the worlds made from now on");
    }
    match build {
        Ok(Some(patched)) => {
            let_in(shared, &mut state, patched);
            report.build_changed = true;
        }
        Ok(None) => {}
        Err(error) => report
            .notes
            .push(format!("the install could not be read again: {error}")),
    }
    report.build = state.build.as_ref().map(|build| build.manifest.clone());
    if !report.restart.is_empty() {
        warn!(keys = ?report.restart, "trvd.yaml changed in keys that take a restart");
    }
    Ok(report)
}

/// Applies `config`'s live `keys`, and keeps them as trvd runs them.
async fn apply_config(
    shared: &Shared,
    state: &mut State,
    config: &Config,
    value: &Value,
    keys: &[String],
) {
    let Some((applied, applied_value)) = state.applied.as_mut() else {
        return;
    };
    for key in keys {
        match key.as_str() {
            "admin.chat_accounts" => {
                let admins: Vec<AccountId> = config
                    .admin
                    .chat_accounts
                    .iter()
                    .map(|&id| AccountId(id))
                    .collect();
                shared.chat_accounts.set(admins.iter().copied());
                let recipe = admins.clone();
                shared
                    .threads
                    .edit_recipe(move |r| r.admins.clone_from(&recipe));
                on_hosts(shared, move |host| host.set_admins(admins.iter().copied())).await;
                applied
                    .admin
                    .chat_accounts
                    .clone_from(&config.admin.chat_accounts);
            }
            "access.allowed_cidrs" => {
                shared.acl.set(config.access.allowed_cidrs.clone());
                applied
                    .access
                    .allowed_cidrs
                    .clone_from(&config.access.allowed_cidrs);
            }
            "world.chaos_forge_event" => {
                let on = config.world.chaos_forge_event;
                shared
                    .threads
                    .edit_recipe(|recipe| recipe.chaos_forge_event = on);
                on_hosts(shared, move |host| host.set_chaos_forge_event(on)).await;
                applied.world.chaos_forge_event = on;
            }
            "store.item_log_days" => {
                let days = config.store.item_log_days;
                shared.reload.item_log_days.store(days, Ordering::Relaxed);
                applied.store.item_log_days = days;
            }
            "world.data_dir" => applied.world.data_dir.clone_from(&config.world.data_dir),
            _ => continue,
        }
        copy_key(applied_value, value, key);
        info!(key = %key, "trvd.yaml's key applied by a reload");
    }
}

/// Reloads on SIGHUP and lets a patched client in when the install's manifest changes, while
/// trvd runs from a configuration file.
pub(crate) fn serve(shared: &Arc<Shared>) {
    if !shared.reload.has_file() {
        return;
    }
    let shared_hup = Arc::clone(shared);
    let stop = shared.shutdown.clone();
    shared.tracker.spawn(async move {
        let Ok(mut hangups) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup())
        else {
            warn!("SIGHUP cannot be caught: reload with `trvctl server reload`");
            return;
        };
        loop {
            tokio::select! {
                () = stop.cancelled() => break,
                got = hangups.recv() => if got.is_none() { break },
            }
            match reload(&shared_hup).await {
                Ok(report) => info!(?report, "reloaded on SIGHUP"),
                Err(error) => warn!(%error, "SIGHUP: nothing reloaded"),
            }
        }
    });
    let shared = Arc::clone(shared);
    let stop = shared.shutdown.clone();
    shared.tracker.clone().spawn(async move {
        loop {
            tokio::select! {
                () = stop.cancelled() => break,
                () = tokio::time::sleep(PATCH_CHECK) => {}
            }
            if manifest_moved(&shared).await {
                match reload(&shared).await {
                    Ok(report) if report.build_changed => {
                        info!(build = ?report.build, "the install was patched: reloaded");
                    }
                    Ok(_) => {}
                    Err(error) => warn!(%error, "the install was patched; nothing reloaded"),
                }
            }
        }
    });
}

/// Whether the install's manifest names a build other than the one let in.
async fn manifest_moved(shared: &Shared) -> bool {
    let state = shared.reload.state.lock().await;
    let (Some((config, _)), Some(build)) = (&state.applied, &state.build) else {
        return false;
    };
    let manifest = config
        .install
        .path
        .join(libretrv_content::fingerprint::MANIFEST_FILE_NAME);
    libretrv_content::fingerprint::read_manifest_version(&manifest)
        .is_ok_and(|version| version != build.manifest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_changed_keys_are_named_by_section_and_key() {
        let old: Value = serde_norway::from_str("a: {x: 1, y: [2]}\nb: {z: true}\n").unwrap();
        let new: Value = serde_norway::from_str("a: {x: 1, y: [3]}\nc: {w: 0}\n").unwrap();
        assert_eq!(changed_keys(&old, &new), ["a.y", "b.z", "c.w"]);
        let mut applied = old.clone();
        copy_key(&mut applied, &new, "a.y");
        copy_key(&mut applied, &new, "b.z");
        assert_eq!(changed_keys(&applied, &new), ["c.w"]);
    }
}

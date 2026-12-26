//! Worlds made ahead of their visitors (`world.keep_ready`). Making one takes a tenth of a second
//! on a fast machine and a second or more on a small one, which the first to go there would wait
//! for. In quiet moments trvd makes the worlds most likely to be visited next, one at a time; until
//! someone comes they sleep.

use std::collections::BTreeMap;

use super::*;
use crate::world::bench::process_time;

/// How long trvd serves before it makes worlds ahead: after a start its players come back first.
const AFTER_START: Duration = Duration::from_secs(20);

/// How long a place whose world could not be made (no free port, say) is left alone.
const AFTER_REFUSAL: Duration = Duration::from_secs(600);

/// The share of the machine's processors trvd may take at most for a moment to be a quiet one.
const QUIET: f64 = 0.5;

/// The worlds kept ready and what tells which they should be.
pub(super) struct Ready {
    /// How many (`world.keep_ready`).
    count: usize,
    started: Instant,
    /// The places players were in, the latest first ([`places`]).
    recent: Vec<Destination>,
    /// The worlds made ahead that nobody came to yet, each with whether it is a new one rather than
    /// one that stopped idle and came back.
    waiting: BTreeMap<WorldId, bool>,
    /// The places whose world could not be made, and when ([`AFTER_REFUSAL`]).
    refused: Vec<(Destination, Instant)>,
    /// When the processor time was last read, and what it was.
    read: Option<(Instant, Duration)>,
}

impl Ready {
    /// Starts from the worlds `shared` serves from its last run, the newest made last visited last.
    pub(super) fn new(shared: &Shared, now: Instant) -> Self {
        let mut served = shared.worlds.all();
        served.sort_by_key(|instance| std::cmp::Reverse(instance.world.id));
        Self {
            count: shared.keep_ready,
            started: now,
            recent: served.iter().filter_map(|i| place_of(&i.world)).collect(),
            waiting: BTreeMap::new(),
            refused: Vec::new(),
            read: None,
        }
    }

    /// Whether `world` was made ahead and still waits for its first visitor: it does not stop idle.
    pub(super) fn waits(&self, world: WorldId) -> bool {
        self.waiting.contains_key(&world)
    }

    /// The world watch's look at `now`: makes at most one world, and only in a quiet moment.
    pub(super) async fn check(&mut self, shared: &Arc<Shared>, now: Instant) {
        // With the store in memory every world is on the store's thread, which a making would hold.
        if self.count == 0 || !shared.threads.threaded() {
            return;
        }
        let quiet = self.quiet(shared, now);
        let settled = now.saturating_duration_since(self.started) >= AFTER_START;
        self.step(shared, quiet && settled).await;
    }

    /// Whether trvd took less than [`QUIET`] of the machine since the last look and no ground waits
    /// to be made for its players. Always where the system does not tell.
    fn quiet(&mut self, shared: &Shared, now: Instant) -> bool {
        let Some(took) = process_time() else {
            return shared.threads.ground_queued() == 0;
        };
        let Some((at, before)) = self.read.replace((now, took)) else {
            return false;
        };
        let cpus = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        let could = now.saturating_duration_since(at).as_secs_f64() * cpus as f64;
        let share = took.saturating_sub(before).as_secs_f64() / could.max(f64::EPSILON);
        share < QUIET && shared.threads.ground_queued() == 0
    }

    async fn step(&mut self, shared: &Arc<Shared>, quiet: bool) {
        let used = in_use(shared);
        self.follow(shared, &used);
        self.refused.retain(|(_, at)| at.elapsed() < AFTER_REFUSAL);
        let wanted = self.wanted(shared, &used);
        // One no longer wanted stops idle as any other.
        let there: Vec<WorldId> = wanted
            .iter()
            .filter_map(|place| Some(live(shared, *place)?.world.id))
            .collect();
        self.waiting.retain(|world, _| there.contains(world));
        if !quiet {
            return;
        }
        // Past its lifetime the hub is made anew at the next login, which waits for it too.
        let expired = |hub: Arc<Instance>| {
            libretrv_world::world_expired(&hub.world, shared.world_lifetime, unix_now())
        };
        if shared.worlds.hub().is_some_and(expired) {
            main_hub(shared).await;
            return;
        }
        for place in wanted {
            let stale = match live(shared, place) {
                None => None,
                Some(instance) if self.ages(shared, &instance) => Some(instance),
                Some(_) => continue,
            };
            if let Some(old) = stale
                && !end_unvisited(shared, &old).await
            {
                continue;
            }
            match make(shared, place).await {
                Ok(Some((world, new))) => {
                    self.waiting.insert(world, new);
                }
                // Someone came first, or another world is being made: the next look tries again.
                Ok(None) => {}
                Err(_) => self.refused.push((place, Instant::now())),
            }
            return;
        }
    }

    /// Notes the places of the worlds `used`, whose visitors came.
    fn follow(&mut self, shared: &Shared, used: &BTreeSet<WorldId>) {
        self.waiting.retain(|world, _| !used.contains(world));
        for instance in shared.worlds.all() {
            if !used.contains(&instance.world.id) {
                continue;
            }
            if let Some(place) = place_of(&instance.world)
                && self.recent.first() != Some(&place)
            {
                self.recent.retain(|of| *of != place);
                self.recent.insert(0, place);
            }
        }
    }

    /// The places whose worlds should be ready, by how likely the next visit is: those players were
    /// in last, the next level up from each, then every other from the lowest level on. One whose
    /// world players are in is ready as it is.
    fn wanted(&self, shared: &Shared, used: &BTreeSet<WorldId>) -> Vec<Destination> {
        let places = places(shared);
        let up = self.recent.iter().filter_map(|place| next_up(*place));
        let mut wanted: Vec<Destination> = Vec::new();
        for place in self.recent.iter().copied().chain(up).chain(places.clone()) {
            let taken = || live(shared, place).is_some_and(|i| used.contains(&i.world.id));
            if places.contains(&place)
                && !wanted.contains(&place)
                && !self.refused.iter().any(|(of, _)| *of == place)
                && !taken()
            {
                wanted.push(place);
            }
            if wanted.len() == self.count {
                break;
            }
        }
        wanted
    }

    /// Whether `instance` was made new, waits for its first visitor, and is past half its lifetime:
    /// who came now would soon find another in its place.
    fn ages(&self, shared: &Shared, instance: &Instance) -> bool {
        let half = shared.world_lifetime.map(|lifetime| lifetime / 2);
        self.waiting.get(&instance.world.id) == Some(&true)
            && libretrv_world::world_expired(&instance.world, half, unix_now())
    }
}

/// Every place a visit makes the world of and `shared` serves, from the lowest level up.
fn places(shared: &Shared) -> Vec<Destination> {
    let tiers = ZoneLevel::all().map(Destination::Tier);
    let adventure2 = shared.adventure2.iter().flat_map(|&key| {
        let levels = ZoneLevel::all().filter(move |&level| key.file().serves(level));
        levels.map(move |level| Destination::Adventure2(key, level))
    });
    let lobby = shared.tower.is_some().then_some(Destination::Lobby);
    let geode = (shared.geode_entry.is_some()).then_some(Destination::GeodeHub);
    tiers
        .chain([Destination::SkyRealm])
        .chain(adventure2)
        .chain(lobby)
        .chain(geode)
        .collect()
}

/// The place whose visits lead to `world`; `None` for a world of another kind, and for one made
/// beside a full one.
fn place_of(world: &libretrv_store::World) -> Option<Destination> {
    use libretrv_world::worlds::{Realm, TierWorld};
    if world.overflow {
        return None;
    }
    match world.kind {
        WorldKind::SkyRealm => Some(Destination::SkyRealm),
        WorldKind::TowerLobby => Some(Destination::Lobby),
        WorldKind::GeodeHub => Some(Destination::GeodeHub),
        WorldKind::Adventure => {
            let made = TierWorld::of_row(world)?;
            Some(match made.realm {
                Realm::Adventure2(key) => Destination::Adventure2(key, made.tier),
                _ => Destination::Tier(made.tier),
            })
        }
        _ => None,
    }
}

/// The same place a level higher, where those who play it go next; `None` for one without levels.
fn next_up(place: Destination) -> Option<Destination> {
    let up = |level: ZoneLevel| ZoneLevel::new(level.get().checked_add(1)?);
    match place {
        Destination::Tier(tier) => up(tier).map(Destination::Tier),
        Destination::Adventure2(key, level) => {
            up(level).map(|level| Destination::Adventure2(key, level))
        }
        _ => None,
    }
}

/// The served world a visit to `place` leads to, if it is live.
fn live(shared: &Shared, place: Destination) -> Option<Arc<Instance>> {
    match place {
        Destination::Tier(tier) => served_tier(shared, tier),
        Destination::SkyRealm => served_sky(shared),
        Destination::Adventure2(key, level) => served_adventure2(shared, key, level),
        Destination::Lobby => served_lobby(shared),
        Destination::GeodeHub => served_geode(shared),
        _ => None,
    }
}

/// Serves the world of `place` as its first visit would: its id, and whether it is a new one.
/// `None` when a visit was faster, or waits for a world of its own.
async fn make(shared: &Arc<Shared>, place: Destination) -> Result<Option<(WorldId, bool)>, i32> {
    let Ok(_creating) = shared.worlds.creation_lock().try_lock() else {
        return Ok(None);
    };
    if live(shared, place).is_some() {
        return Ok(None);
    }
    let (now, seed, began) = (unix_now(), fresh_seed(), Instant::now());
    let instance = serve_made(
        shared,
        "a world made ahead",
        move |store, host| match place {
            Destination::Tier(tier) => host.serve_tier_world(store, tier, now, seed),
            Destination::SkyRealm => host.serve_sky_world(store, now, seed),
            Destination::Adventure2(key, level) => {
                host.serve_adventure2_world(store, key, level, now, seed)
            }
            Destination::Lobby => host.serve_lobby(store),
            Destination::GeodeHub => host.serve_geode_hub(store),
            _ => Err(WorldError::InvalidConfig("no world to make ahead".into())),
        },
    )
    .await?;
    let new = instance.world.created_at.unix_timestamp() >= now;
    info!(
        world = %instance.world.id,
        name = %instance.world.name,
        port = instance.port,
        new,
        took_ms = began.elapsed().as_millis(),
        "a world is ready for its next visitor"
    );
    Ok(Some((instance.world.id, new)))
}

/// Ends `instance`, which nobody ever came to, for a new one to take its place; whether it did.
async fn end_unvisited(shared: &Shared, instance: &Instance) -> bool {
    let world = instance.world.id;
    let Some(lifetime) = shared.world_lifetime else {
        return false;
    };
    // As an idle stop: never while a world change picks its world and assigns it.
    let _stopping = shared.worlds.idle_lock().write().await;
    let _creating = shared.worlds.creation_lock().lock().await;
    let used = in_use(shared);
    let past = i64::try_from(lifetime.as_secs()).unwrap_or(i64::MAX);
    let then = unix_now().saturating_add(past);
    let end = move |store: &mut Store, host: &mut WorldHost| {
        host.end_expired_worlds(store, then, &used).contains(&world)
    };
    let ended = instance.host.call_chore(end).await.unwrap_or(false);
    if ended {
        shared.worlds.stop(world).await;
    }
    ended
}

#[cfg(test)]
mod tests {
    use libretrv_frame::FramingKeys;
    use libretrv_world::SessionId;

    use super::*;

    /// A server that keeps `count` worlds ready, its store in `dir`, so that each world has a thread.
    async fn server(
        dir: &tempfile::TempDir,
        count: usize,
        lifetime: Option<Duration>,
    ) -> crate::server::RunningServer {
        crate::ServerBuilder::new(FramingKeys::new([1; 16], [2; 16]), "TEST-1")
            .store_path(dir.path().join("trvd.db"))
            .hub_entry(Arc::new(crate::HubEntry::synthetic(None).unwrap()))
            .world_lifetime(lifetime)
            .world_idle_stop(Some(Duration::from_secs(600)))
            .keep_ready(count)
            .start()
            .await
            .unwrap()
    }

    fn tier(n: u8) -> Destination {
        Destination::Tier(ZoneLevel::new(n).unwrap())
    }

    /// The tiers whose worlds are served, in order.
    fn tiers(shared: &Shared) -> Vec<u8> {
        let all = shared.worlds.all();
        let mut tiers: Vec<u8> = all.iter().filter_map(|i| i.world.tier).collect();
        tiers.sort_unstable();
        tiers
    }

    /// Quiet moments until the worlds of `want` alone are served. The
    /// server's own watch may hold a making off for a moment.
    async fn until(ready: &mut Ready, shared: &Arc<Shared>, want: &[u8]) {
        for _ in 0..200 {
            ready.step(shared, true).await;
            if tiers(shared) == want {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{:?} served, not {want:?}", tiers(shared));
    }

    /// The lowest tiers first, one at a time and only in a quiet moment; then the level above the one
    /// players are in. A visitor finds the world made, and one still waiting does not stop idle.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn worlds_wait_where_players_go_next() {
        let dir = tempfile::tempdir().unwrap();
        let server = server(&dir, 2, None).await;
        let shared = Arc::clone(&server.shared);
        let mut ready = Ready::new(&shared, Instant::now());
        ready.step(&shared, false).await;
        assert_eq!(tiers(&shared), [0u8; 0], "not in a busy moment");
        until(&mut ready, &shared, &[0]).await;
        until(&mut ready, &shared, &[0, 1]).await;
        ready.step(&shared, true).await;
        assert_eq!(tiers(&shared), [0, 1], "no more than two wait");
        let waiting = live(&shared, tier(1)).unwrap();
        assert!(ready.waits(waiting.world.id));

        // A player visits tier 1: the world that waited, no other. The next up is made now.
        let visited = serve_tier(&shared, ZoneLevel::new(1).unwrap())
            .await
            .unwrap();
        assert_eq!(visited.world.id, waiting.world.id);
        let account = libretrv_store::AccountId(1);
        shared.worlds.entered(SessionId(9), account, &visited);
        until(&mut ready, &shared, &[0, 1, 2]).await;
        assert!(!ready.waits(visited.world.id));
        assert!(ready.waits(live(&shared, tier(2)).unwrap().world.id));

        // Another world players are in moves on what is kept ready: tier 0 waits no more.
        let far = serve_tier(&shared, ZoneLevel::new(7).unwrap())
            .await
            .unwrap();
        shared.worlds.entered(SessionId(10), account, &far);
        until(&mut ready, &shared, &[0, 1, 2, 7, 8]).await;
        assert!(!ready.waits(live(&shared, tier(0)).unwrap().world.id));
        server.shutdown().await;
    }

    /// A world nobody came to in half its lifetime makes way for a new one, so that who comes has
    /// time in it; one a player was in stays until it expires.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn unvisited_world_is_made_anew() {
        let dir = tempfile::tempdir().unwrap();
        let lifetime = Duration::from_secs(3600);
        let server = server(&dir, 1, Some(lifetime)).await;
        let shared = Arc::clone(&server.shared);
        let mut ready = Ready::new(&shared, Instant::now());
        until(&mut ready, &shared, &[0]).await;
        let first = live(&shared, tier(0)).unwrap();
        assert!(!ready.ages(&shared, &first), "made just now");

        assert!(end_unvisited(&shared, &first).await);
        assert_eq!(tiers(&shared), [0u8; 0]);
        until(&mut ready, &shared, &[0]).await;
        let second = live(&shared, tier(0)).unwrap();
        assert_ne!(second.world.id, first.world.id);
        assert_eq!(second.world.name, first.world.name);

        let account = libretrv_store::AccountId(1);
        shared.worlds.entered(SessionId(9), account, &second);
        assert!(!end_unvisited(&shared, &second).await, "a player is in it");
        server.shutdown().await;
    }
}

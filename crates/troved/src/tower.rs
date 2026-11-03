//! The way into the Shadow Tower (Shadow Tower step T3, `trove_world::tower`). The atlas's
//! `stlobby` item leads to its lobby, a world made on its first visit and kept
//! (`crate::travel`). The Loot key or an interaction at one of the lobby's floor portals, within
//! the dungeons' portal reach, asks here ([`Ask`]); the asks are answered one at a time:
//!
//! - a run of the portal's difficulty opened less than the data's `party_window` ago takes the
//!   player in if it is one of its members, or else while it has fewer than `party` members (WEB:
//!   the portal is paid for once); a member already on its way there is not sent again;
//! - otherwise the player opens one: floor_sets' flux for its floor (the one `!floor N` chose, for
//!   that run, else its lowest not cleared this week at the difficulty or higher, step T9) and the
//!   difficulty is taken from it as a craft takes an ingredient, the floor's run is planned and
//!   served at the floor's zone level ([`crate::travel::serve_run`]), and the player goes to its
//!   first room. The flux comes back when the run cannot be made or the opener cannot go there.
//!
//! A player short of the flux is refused as a world change is (`NM_WORLD_INFO`, the requirements'
//! code), one whose floor does not open there ([`Clears::opens`]) with `$ShadowTower_Unreachable`
//! first, as is a `!floor N` that opens at none; a refused choice is dropped, and an account of
//! `admin.chat_accounts` opens any floor. The floor rule, `!floor` and the window are ours.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use tokio::sync::mpsc::UnboundedReceiver;
use tracing::{info, warn};
use trove_store::{AccountId, WorldId};
use trove_world::tower::{Clears, DIFFICULTIES, Difficulty, Tower, TowerData, UNREACHABLE};
use trove_world::worlds::ZoneLevel;

use crate::net::lock;
use crate::protocol;
use crate::server::Shared;
use crate::travel::{self, Destination};

/// A floor portal's use: by whom, of which difficulty, and when.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Ask {
    pub(crate) account: AccountId,
    pub(crate) difficulty: Difficulty,
    pub(crate) at: Instant,
}

/// The tower troved serves, and the floor each player chose (`!floor`), in memory only.
pub(crate) struct Desk {
    pub(crate) tower: Arc<Tower>,
    floors: Mutex<HashMap<AccountId, usize>>,
}

impl Desk {
    pub(crate) fn new(tower: Arc<Tower>) -> Self {
        Self {
            tower,
            floors: Mutex::new(HashMap::new()),
        }
    }
}

/// A run its difficulty's players may still join, and the accounts that went in.
struct Open {
    world: WorldId,
    difficulty: Difficulty,
    at: Instant,
    members: BTreeSet<AccountId>,
}

/// Answers `asks` one at a time until troved shuts down.
pub(crate) fn serve(shared: &Arc<Shared>, mut asks: UnboundedReceiver<Ask>) {
    let served = Arc::clone(shared);
    shared.tracker.spawn(async move {
        let mut open = Vec::new();
        loop {
            let ask = tokio::select! {
                () = served.shutdown.cancelled() => break,
                ask = asks.recv() => ask,
            };
            let Some(ask) = ask else { break };
            enter(&served, &mut open, ask).await;
        }
    });
}

/// Takes the player of `ask` into a run, joined or opened (module docs).
async fn enter(shared: &Arc<Shared>, open: &mut Vec<Open>, ask: Ask) {
    let (Some(desk), Some(session)) = (&shared.tower, shared.registry.in_world(ask.account)) else {
        return;
    };
    let data = desk.tower.data();
    if let Some(run) = run_for(open, &ask, data) {
        // A press while its world change is under way.
        if session.assignment().world == run.world {
            return;
        }
        if travel::change_world(shared, &session, Destination::Run(run.world))
            .await
            .is_ok()
        {
            run.members.insert(ask.account);
        }
        return;
    }
    let clears = stored_clears(shared, ask.account).await;
    let chosen = lock(&desk.floors).get(&ask.account).copied();
    let lowest = || clears.lowest(data.floors.len(), ask.difficulty, now_ms());
    let floor = chosen.unwrap_or_else(lowest);
    if let Some(line) = locked(shared, ask.account, &clears, floor, ask.difficulty) {
        info!(session = session.id, floor, ?ask.difficulty, "a Shadow Tower run refused: its floor is locked");
        // A choice is for one try.
        lock(&desk.floors).remove(&ask.account);
        let _ = session.post_travel(vec![vec![protocol::system_line(session.id, &line)]]);
        travel::refuse(&session, protocol::WORLD_REQUIREMENTS_NOT_MET);
        return;
    }
    let Some(level) = desk.tower.level(floor, ask.difficulty) else {
        return;
    };
    let Ok(cost) = u64::try_from(level.flux) else {
        warn!(floor, ?ask.difficulty, flux = level.flux, "a Shadow Tower run refused: floor_sets' flux is below 0");
        travel::refuse(&session, protocol::WORLD_NOT_FOUND);
        return;
    };
    // floor_sets' levels (INFERRED zone levels, equal in every row).
    let zone = u8::try_from(level.levels[0]).ok().and_then(ZoneLevel::new);
    let (account, flux) = (ask.account, data.flux.clone());
    let fee = move |back| {
        let flux = flux.clone();
        shared
            .store
            .call_world(move |store, host| host.charge(store, account, &flux, cost, back))
    };
    if fee(false).await != Ok(true) {
        info!(session = session.id, floor, ?ask.difficulty, "a Shadow Tower run refused: short of the flux");
        travel::refuse(&session, protocol::WORLD_REQUIREMENTS_NOT_MET);
        return;
    }
    let world = match open_run(shared, &desk.tower, floor, ask.difficulty, zone).await {
        Ok(world) => world,
        Err(code) => {
            let _ = fee(true).await;
            travel::refuse(&session, code);
            return;
        }
    };
    info!(session = session.id, world = %world, floor, ?ask.difficulty, "a Shadow Tower run opened");
    if travel::change_world(shared, &session, Destination::Run(world))
        .await
        .is_err()
    {
        // Nobody can join it now; it ends by its linger.
        let _ = fee(true).await;
        return;
    }
    lock(&desk.floors).remove(&ask.account);
    open.push(Open {
        world,
        difficulty: ask.difficulty,
        at: ask.at,
        members: BTreeSet::from([ask.account]),
    });
}

/// The open run `ask`'s player goes into (module docs): of its difficulty and opened less than the
/// data's `party_window` before the ask, one it is a member of, else one with fewer than `party`
/// members. The runs past their window are dropped.
fn run_for<'a>(open: &'a mut Vec<Open>, ask: &Ask, data: &TowerData) -> Option<&'a mut Open> {
    let window = Duration::from_secs(data.party_window);
    open.retain(|run| ask.at.saturating_duration_since(run.at) < window);
    let of = |run: &Open| run.difficulty == ask.difficulty;
    let member = open
        .iter()
        .position(|run| of(run) && run.members.contains(&ask.account));
    let joined = member.or_else(|| {
        let room = |run: &Open| of(run) && run.members.len() < data.party;
        open.iter().position(room)
    });
    joined.map(|at| &mut open[at])
}

/// Floor `floor`'s run at `difficulty`, its draws seeded by the clock (ours), its pieces read off
/// the async runtime ([`Tower::run`]), served at the zone level `zone` and named after its floor
/// and difficulty. `Err` holds the refusal's code.
async fn open_run(
    shared: &Arc<Shared>,
    tower: &Arc<Tower>,
    floor: usize,
    difficulty: Difficulty,
    zone: Option<ZoneLevel>,
) -> Result<WorldId, i32> {
    let seed = now_ms().cast_unsigned();
    let tower = Arc::clone(tower);
    let pads = tokio::task::spawn_blocking(move || tower.run(floor, difficulty, seed)).await;
    let pads = match pads {
        Ok(Ok(pads)) => pads,
        Ok(Err(error)) => {
            warn!(floor, %error, "a Shadow Tower run cannot be planned");
            return Err(protocol::WORLD_NOT_FOUND);
        }
        Err(_) => return Err(protocol::WORLD_NOT_FOUND),
    };
    let starts: Vec<[f32; 3]> = pads.runs().iter().map(|room| room.start).collect();
    info!(floor, ?difficulty, rooms = %pads.profile(), ?starts, "a Shadow Tower run planned");
    let label = format!("floor{floor}-{difficulty:?}").to_ascii_lowercase();
    Ok(travel::serve_run(shared, pads, label, zone).await?.world.id)
}

/// `!floor N` from any player: the floor of its next run, 1 to the tower's floors, if it opens at
/// some difficulty; the system line that answers it, or `None` for another line or no tower.
pub(crate) async fn floor_line(shared: &Shared, account: AccountId, text: &str) -> Option<String> {
    let desk = shared.tower.as_ref()?;
    let mut words = text.split_whitespace();
    if !words.next()?.eq_ignore_ascii_case("!floor") {
        return None;
    }
    let floors = desk.tower.data().floors.len();
    let floor = words.next().and_then(|word| word.parse().ok());
    Some(match floor.filter(|floor| (1..=floors).contains(floor)) {
        Some(floor) if words.next().is_none() => {
            let clears = stored_clears(shared, account).await;
            if let Some(line) = locked(shared, account, &clears, floor, Difficulty::Normal) {
                return Some(line);
            }
            lock(&desk.floors).insert(account, floor);
            format!("The next Shadow Tower run you open is floor {floor}.")
        }
        _ => format!("Usage: !floor <1 to {floors}>"),
    })
}

/// The floors `account` cleared, as the store keeps them; none when it cannot be read.
async fn stored_clears(shared: &Shared, account: AccountId) -> Clears {
    let read = shared
        .store
        .call_world(move |store, host| host.stored_clears(store, account));
    read.await.unwrap_or_default()
}

/// The refusal of floor `floor` at the difficulty `at` for the player of `account`, of `clears`,
/// `None` when it opens or the account is in `admin.chat_accounts` (ours, for checks of the higher
/// floors): [`UNREACHABLE`] as the install's language reads it, {0} the difficulty's name and {1}
/// the floor below, else the key alone.
fn locked(
    shared: &Shared,
    account: AccountId,
    clears: &Clears,
    floor: usize,
    at: Difficulty,
) -> Option<String> {
    let admin = shared.chat_accounts.ids().any(|admin| admin == account);
    if admin || clears.opens(floor, at, now_ms()) {
        return None;
    }
    let names = &shared.world_content.names;
    let name = DIFFICULTIES[at as usize];
    let name = names.get(name).map_or(name, String::as_str);
    let text = names.get(UNREACHABLE).map_or(UNREACHABLE, String::as_str);
    let below = (floor - 1).to_string();
    Some(text.replace("{0}", name).replace("{1}", &below))
}

/// The wall clock, Unix milliseconds, which the tower's weeks and crafting's resets go by.
pub(crate) fn now_ms() -> i64 {
    let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    i64::try_from(since.map_or(0, |since| since.as_millis())).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A run takes back its members and, while it has room, others of its difficulty; past its
    /// window, nobody. The party and the window are made up.
    #[test]
    fn a_run_takes_a_party_of_its_difficulty_within_its_window() {
        let data = TowerData {
            party: 2,
            party_window: 30,
            ..TowerData::builtin().clone()
        };
        let opened = Instant::now();
        let mut open = vec![Open {
            world: WorldId(7),
            difficulty: Difficulty::Normal,
            at: opened,
            members: BTreeSet::from([AccountId(1)]),
        }];
        // The run `account` goes into at a portal of `difficulty` `after` seconds on, and joins.
        let mut goes = |account, difficulty, after| {
            let at = opened + Duration::from_secs(after);
            let account = AccountId(account);
            let ask = Ask {
                account,
                difficulty,
                at,
            };
            let run = run_for(&mut open, &ask, &data)?;
            run.members.insert(account);
            Some(run.world)
        };
        assert_eq!(goes(2, Difficulty::Hard, 1), None);
        assert_eq!(goes(2, Difficulty::Normal, 1), Some(WorldId(7)));
        // Full: a third opens its own, and a member goes back until the window closes.
        assert_eq!(goes(3, Difficulty::Normal, 2), None);
        assert_eq!(goes(1, Difficulty::Normal, 29), Some(WorldId(7)));
        assert_eq!(goes(2, Difficulty::Normal, 30), None);
    }
}

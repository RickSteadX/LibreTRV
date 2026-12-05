//! The world host's part of the Rally of Heroes (`libretrv_world::club_heroes`): a Hero Rally
//! Point's use, `BanishNpc`, the heroes' departures at the think, and what each
//! shows: the spawns, the `adventureservice` row of each changed point to every player of the
//! club's world ([`crate::protocol::clubs::adventure_row_delta`]), the club's state again to its
//! online members (`Club` f20, through `crate::clubs::ClubPost::State`), and the board at each
//! entry. A refusal is the `$ClubUI_FixtureFailure_*` notice of its kind (ours, as part A's world
//! notices).
//!
//! The club parts meet here: each [`HeroLog`] goes to the club log (part D, [`log_entry`]), a
//! banish is paid from the Clubit vault (part E, [`club_pay`]), and a hero's adventure gives its
//! club experience as any club adventure taken in the club's world (part D, `club_progress`).

use std::sync::PoisonError;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use libretrv_store::{Actor, ClubChange, FixtureChange, Store};
use libretrv_world::club_heroes::{HeroLog, HeroRefusal, RallyChange};
use libretrv_world::clubs::{ClubId, LogEntry, LogKind, Plan, SharedClubs};
use libretrv_world::{EntityId, SessionId};
use tracing::{debug, error, warn};

use super::{Delivery, WorldHost};
use crate::protocol::clubs::{ADVENTURES, adventure_board_body, adventure_row_delta, club_notice};

/// `entry` as a club log entry at `now` (Unix ms): types 33 and 35, f3 the actor (0 for a hero
/// that came by itself), f5 a banish's Clubits, f7 the hero's name key
/// `$prefabs_npc_fixtures_adventure_*_name` (research3).
fn log_entry(entry: &HeroLog, now: i64) -> LogEntry {
    let kind = if entry.kind == 35 {
        LogKind::NpcChanged
    } else {
        LogKind::NpcAdded
    };
    let mut logged = kind.at(now).text(hero_name_key(&entry.prefab));
    if let Some(actor) = entry.actor {
        logged = logged.by(actor);
    }
    if entry.cost > 0 {
        logged = logged.count(entry.cost);
    }
    logged
}

/// Whether `club` paid `amount` Clubits from its vault (part E's, `book`'s): the payment stored,
/// then the book's; refused when the vault holds less (the store refuses it too).
fn club_pay(store: &mut Store, book: Option<&SharedClubs>, club: ClubId, amount: i64) -> bool {
    if amount <= 0 {
        return true;
    }
    let Some(book) = book else {
        return false;
    };
    let held = (book.read().unwrap_or_else(PoisonError::into_inner))
        .club(club)
        .map_or(0, |found| found.fixtures.clubits);
    if held < amount {
        return false;
    }
    let paid = ClubChange::Fixture(FixtureChange::Clubits {
        club,
        delta: -amount,
        cap: None,
    });
    if let Err(error) = store
        .clubs()
        .write(Actor::server(), None, std::slice::from_ref(&paid))
    {
        warn!(%error, "a banish's Clubits could not be paid");
        return false;
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let plan = Plan {
        at: now.map_or(0, |now| i64::try_from(now.as_secs()).unwrap_or(i64::MAX)),
        changes: vec![paid],
        touched: [club].into(),
        ..Plan::default()
    };
    (book.write().unwrap_or_else(PoisonError::into_inner)).apply(&plan);
    true
}

/// The `$prefabs_…_name` key of `prefab`, as the club log's f7 names a hero (research3).
pub(crate) fn hero_name_key(prefab: &str) -> String {
    format!("$prefabs_{}_name", prefab.replace('/', "_"))
}

impl WorldHost {
    /// `session`'s player's use of `subject` (its interaction `counter`): when it is a Hero Rally
    /// Point, heroes summoned (module docs); whether it was one.
    pub(super) fn use_rally_point(
        &mut self,
        store: &mut Store,
        session: SessionId,
        subject: i64,
        counter: i64,
    ) -> bool {
        let Ok(id) = u64::try_from(subject) else {
            return false;
        };
        let now = Instant::now();
        let Some(done) = (self.registry).use_rally_point(store, session, EntityId(id), now) else {
            return false;
        };
        match done {
            Ok(change) => self.rally_changed(change),
            Err(refusal) => {
                if let Some(entity) = self.members.get(&session).map(|member| member.entity) {
                    self.cancel_interaction(session, entity, counter);
                }
                self.hero_refused(session, refusal);
            }
        }
        true
    }

    /// `BanishNpc (slot, …)` of `session`'s player: the hero at its club's point `slot` banished,
    /// its Clubits paid ([`club_pay`]).
    pub(crate) fn banish_hero(&mut self, store: &mut Store, session: SessionId, slot: u8) {
        let book = self.clubs.clone();
        let pay = |store: &mut Store, club, cost| club_pay(store, book.as_ref(), club, cost);
        match self.registry.banish_hero(store, session, slot, pay) {
            Ok(change) => self.rally_changed(change),
            Err(refusal) => self.hero_refused(session, refusal),
        }
    }

    /// The heroes whose stay ended by `now` gone, and new ones come where the data says so.
    pub(super) fn heroes_leave(&mut self, store: &mut Store, now: Instant) {
        for change in self.registry.heroes_leave(store, now) {
            self.rally_changed(change);
        }
    }

    /// The adventure board `session`'s player's entry of its club's world shows: the service, its
    /// component and the board ([`adventure_board_body`]); `None` elsewhere, or when the club's
    /// services were left out.
    pub(super) fn hero_entry_body(&self, session: SessionId) -> Option<(u64, u64, Vec<u8>)> {
        self.chest_service()?;
        let world = self.registry.world_of(session)?;
        let [_, _, _, service] = self.registry.instance(world)?.club_world_services()?;
        let rows = self.registry.rally_board(world)?;
        match adventure_board_body(&rows) {
            Ok(body) => Some((service.0, ADVENTURES, body)),
            Err(error) => {
                error!(%error, "a club's adventure board could not be built");
                None
            }
        }
    }

    /// Shows `change`: its spawns and despawns, each changed point's row to every player of the
    /// club's world, its log entries and Clubits, and the club's state to its online members.
    pub(super) fn rally_changed(&mut self, change: RallyChange) {
        let RallyChange {
            club,
            world,
            slots,
            events,
            log,
            cost,
        } = change;
        self.route(events, None);
        let now = self.registry.wall_ms(Instant::now());
        let entries: Vec<LogEntry> = log.iter().map(|entry| log_entry(entry, now)).collect();
        if !entries.is_empty() {
            self.club_log(club, entries);
        }
        if cost > 0 {
            debug!(club = club.0, cost, "a hero banished");
            // The vault paid: the world's fixture services and the members' states (part E).
            self.club_fixtures_changed(club);
        }
        let service = (self.chest_service())
            .and_then(|_| self.registry.instance(world))
            .and_then(libretrv_world::Instance::club_world_services)
            .map(|[_, _, _, service]| service.0);
        let rows = self.registry.rally_board(world);
        if let (Some(service), Some(rows)) = (service, rows) {
            let mut updates = Vec::new();
            for slot in slots {
                let row = rows.get(usize::from(slot)).and_then(Option::as_ref);
                match adventure_row_delta(service, slot, row) {
                    Ok(update) => updates.push(update),
                    Err(error) => error!(%error, "a club's adventure row could not be built"),
                }
            }
            let sessions: Vec<SessionId> = (self.members.keys().copied())
                .filter(|session| self.registry.world_of(*session) == Some(world))
                .collect();
            for session in sessions {
                self.deliver_frame(session, updates.clone(), Delivery::Reliable);
            }
        }
        self.club_state_told(club);
    }

    /// Tells `session`'s client why its hero request was refused, and counts it.
    fn hero_refused(&mut self, session: SessionId, refusal: HeroRefusal) {
        debug!(%refusal, "a hero request refused");
        self.count_refused(&refusal);
        let notice = club_notice(refusal.notice(), &[]);
        self.deliver_frame(session, vec![notice], Delivery::Reliable);
    }
}

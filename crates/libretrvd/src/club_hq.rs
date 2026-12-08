//! The hub's club portals (data/club_hq.yaml; docs/flows.md "Club HQ portals"), the plan's
//! decision 11: the hub entry's three "Currently Active NPC" portals lead to the top clubs of
//! board 1100 and to the trending club world. The world hosts of the hubs pick and show them
//! (`crate::world::host`'s `club_hq`); [`serve`] tells each hub's host, every `refresh_s`, how
//! many players each club's world holds now, which the trending pick reads and which a hub's host
//! cannot see from its own thread.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use libretrv_store::{WorldId, WorldKind};
use libretrv_world::clubs::ClubId;
use serde::Deserialize;
use tracing::debug;

use crate::server::Shared;

const CLUB_HQ_YAML: &str = include_str!("../../../data/club_hq.yaml");

/// data/club_hq.yaml.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ClubHqData {
    /// Whether the portals lead anywhere.
    pub(crate) on: bool,
    /// The hub entry's club portals, by prefab.
    pub(crate) prefab: String,
    /// What each leads to, the one of the highest x first.
    pub(crate) picks: Vec<Pick>,
    /// Seconds between two looks.
    pub(crate) refresh_s: u64,
}

impl ClubHqData {
    /// The time between two looks.
    pub(crate) fn refresh(&self) -> Duration {
        Duration::from_secs(self.refresh_s.max(1))
    }
}

/// What a club portal leads to (data/club_hq.yaml `picks`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Pick {
    /// The best club of board 1100 an earlier `Board` does not lead to.
    Board,
    /// The club world with the most players now.
    Trending,
}

/// The built-in data/club_hq.yaml.
pub(crate) fn data() -> &'static ClubHqData {
    static DATA: LazyLock<ClubHqData> =
        LazyLock::new(|| serde_norway::from_str(CLUB_HQ_YAML).expect("data/club_hq.yaml"));
    &DATA
}

/// The players in each live club's world now, a club with none left out: its sessions in it or on
/// their way there.
fn club_players(shared: &Shared) -> Vec<(ClubId, usize)> {
    let mut by_world: HashMap<WorldId, usize> = HashMap::new();
    for session in shared.registry.live_sessions() {
        *by_world.entry(session.assignment().world).or_default() += 1;
    }
    let book = shared.clubs.read();
    let clubs = book.clubs();
    clubs
        .filter_map(|club| Some((club.id, *by_world.get(&club.world)?)))
        .collect()
}

/// Every `refresh_s`, each live hub's host is told the players in each club's world
/// (`WorldHost::set_club_players`), until trvd shuts down.
pub(crate) fn serve(shared: &Arc<Shared>) {
    let data = data();
    if !data.on {
        return;
    }
    let task = Arc::clone(shared);
    shared.tracker.spawn(async move {
        loop {
            let players = club_players(&task);
            let hubs = task.worlds.all().into_iter();
            for hub in hubs.filter(|instance| instance.world.kind == WorldKind::Hub) {
                let players = players.clone();
                let posted = (hub.host).post_world(move |_, host| host.set_club_players(players));
                if !posted {
                    debug!("a hub's thread was gone for its club portals");
                }
            }
            tokio::select! {
                () = task.shutdown.cancelled() => return,
                () = tokio::time::sleep(data.refresh()) => {}
            }
        }
    });
}

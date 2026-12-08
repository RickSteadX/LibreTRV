//! The lines told to every player of the server (docs/flows.md "Broadcasts"): a rare loot, a
//! class at its max level or a prime Paragon level, a phone's line. The world hosts decide them
//! (`crate::world::host::broadcasts`, data/broadcasts.yaml) and shout them here ([`Shouts`]);
//! [`serve`] puts each in every live session's chat on the AS (`crate::protocol`'s
//! `loot_announcement`, `level_broadcast` and `phone_line`), and takes a phone's mark on a
//! friend's name, and a referral counted, to the friend's or the inviter's world host.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use libretrv_store::AccountId;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tracing::debug;

use crate::net::lock;
use crate::protocol;
use crate::server::Shared;
use crate::sessions::Session;

/// What a world host shouts: a line for every player, each as its own client takes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Shout {
    /// The player `looter` named `name` looted `item` from the box `source`, in the window too
    /// with `window`.
    Loot {
        looter: AccountId,
        name: String,
        item: String,
        source: String,
        window: bool,
    },
    /// The player `player` named `name` reached its class's max level, or the Paragon level
    /// `prime`, as the class shown `class`, in the colour `colour`.
    Level {
        player: AccountId,
        name: String,
        class: String,
        colour: i32,
        prime: Option<u32>,
    },
    /// A phone's line: the text of `key` with `args`, in `colour`, from `sender`; with `mark`, the
    /// name colour left on a friend's name, `(friend, colour, hours)`.
    Phone {
        sender: AccountId,
        key: String,
        colour: i32,
        args: Vec<String>,
        mark: Option<(AccountId, i64, u32)>,
    },
    /// A system line for the chat admins and moderators online alone.
    Admins(String),
    /// No line: a referral of `inviter`'s counted, which its world host tells it
    /// (`crate::world::host::WorldHost::referral_counted`).
    Referred { inviter: AccountId },
}

/// Where the hosts shout, and when each account's phone last spoke, which every host shares so
/// that a world change keeps the cooldown. Cheap to clone.
#[derive(Clone, Debug)]
pub(crate) struct Shouts {
    sender: UnboundedSender<Shout>,
    last_phone: Arc<Mutex<HashMap<AccountId, Instant>>>,
}

impl Shouts {
    /// The shouts and what hears them ([`serve`]).
    pub(crate) fn new() -> (Self, UnboundedReceiver<Shout>) {
        let (sender, heard) = unbounded_channel();
        let last_phone = Arc::default();
        (Self { sender, last_phone }, heard)
    }

    /// Sends `shout` on; dropped when trvd is stopping.
    pub(crate) fn shout(&self, shout: Shout) {
        if self.sender.send(shout).is_err() {
            debug!("a broadcast after the broadcasts stopped; dropped");
        }
    }

    /// Whether `account`'s phone may speak at `now`, its last line `cooldown` ago or more; noted
    /// as its last line when it may.
    pub(crate) fn phone_ready(&self, account: AccountId, cooldown: Duration, now: Instant) -> bool {
        let mut last = lock(&self.last_phone);
        let ready = last
            .get(&account)
            .is_none_or(|at| now.saturating_duration_since(*at) >= cooldown);
        if ready {
            last.retain(|_, at| now.saturating_duration_since(*at) < cooldown);
            last.insert(account, now);
        }
        ready
    }
}

/// Tells every live session each shout of the hosts (`shouts`), until trvd shuts down.
pub(crate) fn serve(shared: &Arc<Shared>, mut shouts: UnboundedReceiver<Shout>) {
    let served = Arc::clone(shared);
    shared.tracker.spawn(async move {
        loop {
            let shout = tokio::select! {
                () = served.shutdown.cancelled() => break,
                shout = shouts.recv() => shout,
            };
            let Some(shout) = shout else {
                break;
            };
            let told = tell(&served, &shout);
            debug!(told, "a broadcast told");
        }
    });
}

/// Puts `shout` in the chat of every live session that can show it; returns how many. A phone's
/// mark goes to its friend's world host, or the store thread's when it is in none.
pub(crate) fn tell(shared: &Shared, shout: &Shout) -> u32 {
    if let Shout::Admins(text) = shout {
        crate::moderation::tell_admins(shared, text);
        return 0;
    }
    if let Shout::Referred { inviter } = *shout {
        let posted = (shared.host_of(inviter))
            .post_world(move |store, host| host.referral_counted(store, inviter));
        if !posted {
            debug!("a referral found no world thread");
        }
        return 0;
    }
    let mut told = 0;
    for session in shared.registry.live_sessions() {
        if line(&session, shout).is_some_and(|line| session.post_line(line)) {
            told += 1;
        }
    }
    if let Shout::Phone {
        mark: Some((friend, colour, hours)),
        ..
    } = *shout
    {
        let posted = (shared.host_of(friend))
            .post_world(move |store, host| host.mark_name(store, friend, colour, hours));
        if !posted {
            debug!("a phone's mark found no world thread");
        }
    }
    told
}

/// `shout`'s line as `session`'s client takes it: the loot and level lines name the global chat
/// channel it joined (none shows a level line without one, so none is sent).
fn line(session: &Session, shout: &Shout) -> Option<libretrv_codec::RawMessage> {
    let channel = session.first_global_channel();
    match shout {
        Shout::Loot {
            looter,
            name,
            item,
            source,
            window,
        } => {
            let looter = u32::try_from(looter.0).unwrap_or_default();
            Some(protocol::loot_announcement(
                session.id,
                (looter, name),
                (item, source),
                channel.as_deref().unwrap_or_default(),
                *window,
            ))
        }
        Shout::Level {
            player,
            name,
            class,
            colour,
            prime,
        } => Some(protocol::level_broadcast(
            session.id,
            (player.0, name),
            class,
            (*colour, &channel?),
            prime.map(i64::from),
        )),
        Shout::Phone {
            sender,
            key,
            colour,
            args,
            ..
        } => Some(protocol::phone_line(
            session.id,
            sender.0,
            (key, *colour),
            args,
        )),
        Shout::Admins(_) | Shout::Referred { .. } => None,
    }
}

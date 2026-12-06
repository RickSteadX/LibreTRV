//! What the world hosts tell every player of the server (docs/flows.md "Broadcasts"), shouted to
//! `crate::broadcasts`, which puts each line in every live session's chat:
//!
//! - a rare loot from a box ([`WorldHost::announce_loot`], data/broadcasts.yaml `loot`);
//! - a class at its max level or a prime Paragon level ([`WorldHost::broadcast_levels`]);
//! - a phone's line ([`WorldHost::use_phone`]): a used item of 0x1F0
//!   ([`libretrv_content::tables::BroadcastItem`]) sends `BroadcastMessage (string)` on it, a
//!   Proclaim-a-Phone's line, or `BroadcastForFriend (int64 friend)`, a Heart-a-Phone's,
//!   Fishy-Phone's or Hart-a-Phone's, as the client asks for a text or a friend by the item's kind
//!   (FACT `FUN_140211870`: a text of 140 characters at most, the friends list's picker). A use
//!   asks the player's Trove Mastery Rank to reach the item's, a friend phone a friend; a line is
//!   refused within the cooldown of the account's last ([`PhonesData::cooldown_s`]) or while it is
//!   muted on the global channels, the phone kept. A line takes one phone; a friend phone leaves
//!   its colour on the friend's name for hours (`WorldHost::mark_name`). The Club Phone and the
//!   PvP-a-Phone place portals, which trvd does not serve: refused, the phone kept.

use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use libretrv_content::tables::{BroadcastItem, ItemDef};
use libretrv_store::{Relation, Store, StoreError};
use libretrv_world::InventoryError;
use libretrv_world::progress::{MAX_LEVEL, Progress};
use libretrv_world::{ClassId, EntityId, Outgoing, SessionId, WorldEvent};
use serde::Deserialize;
use tracing::{debug, info};

use super::WorldHost;
use crate::broadcasts::{Shout, Shouts};
use crate::protocol;

const BROADCASTS_YAML: &str = include_str!("../../../../../data/broadcasts.yaml");

/// data/broadcasts.yaml.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BroadcastsData {
    pub(crate) loot: LootData,
    pub(crate) levels: LevelsData,
    pub(crate) phones: PhonesData,
}

/// Which loot is told (data/broadcasts.yaml `loot`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LootData {
    /// A draw of a box's rare tier, when the box has other tiers too.
    pub(crate) rare_tier: bool,
    /// Items told from any box, each `*` any text.
    pub(crate) items: Vec<String>,
    /// Items never told.
    pub(crate) except: Vec<String>,
    /// Items told in the window too.
    pub(crate) window: Vec<String>,
}

/// The level lines (data/broadcasts.yaml `levels`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LevelsData {
    pub(crate) max: bool,
    pub(crate) prime: bool,
    pub(crate) colour: [u8; 3],
}

/// The phones (data/broadcasts.yaml `phones`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PhonesData {
    /// Seconds between two lines of one account.
    pub(crate) cooldown_s: u64,
    pub(crate) marks: Marks,
}

/// The mark each friend phone leaves on the friend's name.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Marks {
    pub(crate) friend: Mark,
    pub(crate) pinzo: Mark,
    pub(crate) fish: Mark,
}

/// A name colour (`KPlayerTitleColorType`) for hours.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Mark {
    pub(crate) colour: i64,
    pub(crate) hours: u32,
}

impl BroadcastsData {
    /// The data file built into the binary.
    ///
    /// # Panics
    ///
    /// Never: the broadcasts test reads it.
    pub(crate) fn builtin() -> &'static Self {
        static DATA: LazyLock<BroadcastsData> = LazyLock::new(|| {
            serde_norway::from_str(BROADCASTS_YAML).expect("data/broadcasts.yaml reads")
        });
        &DATA
    }

    /// Whether a draw of `item` (tier `tier`, 0 common to 2 rare) from `source` is told, and in
    /// the window too: `None` when it is not.
    fn loot_told(&self, source: Option<&ItemDef>, item: &str, tier: i64) -> Option<bool> {
        let glob = libretrv_world::data::glob;
        let loot = &self.loot;
        if loot.except.iter().any(|pattern| glob(pattern, item)) {
            return None;
        }
        let tiered = (source.and_then(|def| def.lockbox.as_ref())).is_some_and(|lockbox| {
            lockbox.tiers[..2]
                .iter()
                .any(|tag| *tag != lockbox.tiers[2])
        });
        let rare = loot.rare_tier && tier >= 2 && tiered;
        let listed = loot.items.iter().any(|pattern| glob(pattern, item));
        (rare || listed).then(|| loot.window.iter().any(|pattern| glob(pattern, item)))
    }

    /// The mark a phone of `kind` leaves on the friend's name.
    fn mark(&self, kind: i64) -> Option<Mark> {
        let marks = &self.phones.marks;
        match kind {
            BroadcastItem::FRIEND => Some(marks.friend),
            BroadcastItem::PINZO => Some(marks.pinzo),
            BroadcastItem::FISH => Some(marks.fish),
            _ => None,
        }
    }
}

/// A phone's use as the client sends it on the item's 0x1F0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PhoneUse {
    /// `BroadcastMessage (string)`: a Proclaim-a-Phone's text.
    Message(String),
    /// `BroadcastForFriend (int64)`: the friend's social id, its local account id.
    Friend(i64),
    /// `BroadcastForClub ()`.
    Club,
    /// `BroadcastPVPPortal ()`.
    PvpPortal,
}

/// The key of a free-form phone's line, "{0} proclaims, \"{1}\"" (FACT, languages/en; INFERRED
/// that the official server sent it, the captured lines' keys being redacted but the
/// Heart-a-Phone's).
pub(crate) const PROCLAIM_KEY: &str = "$Broadcast_Proclaim";
/// The line that refuses a phone within its cooldown, "Please wait a bit before sending this
/// message again." (FACT, languages/en; the exe never names it, so the server sent it).
pub(crate) const TOO_SPAMMY_KEY: &str = "$Broadcast_TooSpammy";
/// The most UTF-16 units of a free-form phone's text (FACT `FUN_140211870`: the prompt's 0x8C).
pub(crate) const MOST_TEXT: usize = 140;

/// Why a phone's use was refused ([`WorldHost::use_phone`]); the phone is kept. Messages hold no
/// name or text.
#[derive(Debug, thiserror::Error)]
pub(crate) enum PhoneRefusal {
    #[error("the player is in no world")]
    NotInWorld,
    #[error("the player holds no such item")]
    NotHeld,
    #[error("the item is no phone, or not one of this use")]
    NotAPhone,
    #[error("the player's Trove Mastery Rank is below the phone's")]
    Mastery,
    #[error("the account's last phone line is within the cooldown")]
    TooSoon,
    #[error("the player is muted on the global channels")]
    Muted,
    #[error("the line's text is empty, too long or holds a control character")]
    BadText,
    #[error("the one named is not the player's friend")]
    NotAFriend,
    #[error("the phone places portals, which the server does not serve")]
    NotServed,
    #[error(transparent)]
    Inventory(#[from] InventoryError),
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl WorldHost {
    /// Sets where the host shouts (`crate::broadcasts`); none in a test, where nothing is told.
    pub(crate) fn set_shouts(&mut self, shouts: Shouts) {
        self.shouts = Some(shouts);
    }

    /// Tells the chat admins and moderators online, wherever they play, `text`
    /// (`crate::moderation::tell_admins`).
    pub(super) fn tell_admins(&self, text: String) {
        self.shout(Shout::Admins(text));
    }

    fn shout(&self, shout: Shout) {
        if let Some(shouts) = &self.shouts {
            shouts.shout(shout);
        }
    }

    /// The name the others know `session`'s player by.
    fn broadcast_name(&self, session: SessionId) -> Option<String> {
        self.listeners(session).map(|listeners| listeners.name)
    }

    /// `session`'s player's open of its box `source` (module docs), whose events are `events`.
    pub(super) fn announce_loot(
        &self,
        session: SessionId,
        source: Option<&str>,
        events: &[Outgoing],
    ) {
        let reward = events.iter().find_map(|outgoing| match &outgoing.event {
            WorldEvent::LockboxOpened { reward, .. } => Some(reward),
            _ => None,
        });
        let (Some(source), Some(reward), Some(member)) =
            (source, reward, self.members.get(&session))
        else {
            return;
        };
        let content = self.registry.content();
        let data = BroadcastsData::builtin();
        let def = content.items.get(source);
        let Some(window) = data.loot_told(def, &reward.prefab, reward.tier) else {
            return;
        };
        let Some(name) = self.broadcast_name(session) else {
            return;
        };
        self.shout(Shout::Loot {
            looter: member.account,
            name,
            item: reward.prefab.clone(),
            source: source.to_owned(),
            window,
        });
    }

    /// `session`'s player's class `class` went from level `before` and Paragon level
    /// `paragon` to `after` (module docs): its max level reached, else the last prime Paragon
    /// level passed, told as the HUD shows it, modulo the rollover.
    pub(super) fn broadcast_levels(
        &self,
        session: SessionId,
        class: ClassId,
        (before, paragon): (u32, u32),
        after: Progress,
    ) {
        let data = &BroadcastsData::builtin().levels;
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let content = self.registry.content();
        let Some(entry) = content.classes.get(class) else {
            return;
        };
        let rewards = content.class_gear.get(&entry.key).map(|gear| &gear.paragon);
        // The level as the HUD shows it, past the rollover counted anew.
        let rollover = crate::world::content::RewardsData::builtin()
            .paragon
            .rollover
            .max(1);
        let is_prime = |shown: u32| rewards.is_some_and(|rewards| rewards.is_prime(shown.into()));
        let mut passed = ((paragon + 1)..=after.paragon)
            .rev()
            .map(|level| level % rollover);
        let prime = passed.find(|shown| is_prime(*shown));
        let max = before < MAX_LEVEL && after.level >= MAX_LEVEL;
        let prime = match (max && data.max, prime.filter(|_| data.prime)) {
            (true, _) => None,
            (false, Some(level)) => Some(level),
            (false, None) => return,
        };
        let Some(name) = self.broadcast_name(session) else {
            return;
        };
        let class = entry
            .display_name
            .clone()
            .unwrap_or_else(|| entry.key.clone());
        self.shout(Shout::Level {
            player: member.account,
            name,
            class,
            colour: protocol::packed_colour(data.colour),
            prime,
        });
    }

    /// `session`'s player's use `phone` of its phone `item` (module docs), its client `muted` on
    /// the global channels.
    ///
    /// # Errors
    ///
    /// The [`PhoneRefusal`]; nothing is told or taken then.
    pub(crate) fn use_phone(
        &mut self,
        store: &mut Store,
        session: SessionId,
        (item, phone): (i64, PhoneUse),
        muted: bool,
    ) -> Result<(), PhoneRefusal> {
        let member = self.members.get(&session).ok_or(PhoneRefusal::NotInWorld)?;
        let (account, mastery) = (member.account, member.mastery.level);
        let id = EntityId(u64::try_from(item).map_err(|_| PhoneRefusal::NotHeld)?);
        let inventory = self
            .registry
            .inventory(session)
            .ok_or(PhoneRefusal::NotHeld)?;
        let (kind, at, slot) = inventory.usable(id).ok_or(PhoneRefusal::NotHeld)?;
        let content = Arc::clone(self.registry.content());
        let def = content.items.get(&slot.item.prefab);
        let broadcast = def.and_then(|def| def.broadcast.as_ref());
        let broadcast = broadcast.ok_or(PhoneRefusal::NotAPhone)?;
        let fits = match (&phone, broadcast.kind) {
            (PhoneUse::Message(_), BroadcastItem::FREE_FORM) => true,
            (
                PhoneUse::Friend(_),
                BroadcastItem::FRIEND | BroadcastItem::FISH | BroadcastItem::PINZO,
            ) => true,
            (PhoneUse::Club, BroadcastItem::CLUB)
            | (PhoneUse::PvpPortal, BroadcastItem::PVP_PORTAL) => {
                return Err(PhoneRefusal::NotServed);
            }
            _ => false,
        };
        if !fits {
            return Err(PhoneRefusal::NotAPhone);
        }
        if i64::from(mastery) < broadcast.mastery {
            return Err(PhoneRefusal::Mastery);
        }
        if muted {
            return Err(PhoneRefusal::Muted);
        }
        let name = self
            .broadcast_name(session)
            .ok_or(PhoneRefusal::NotInWorld)?;
        let data = BroadcastsData::builtin();
        let (key, args, mark) = match phone {
            PhoneUse::Message(text) => {
                let text = text.trim_end_matches('\0').trim().to_owned();
                let long = text.encode_utf16().nth(MOST_TEXT).is_some();
                if text.is_empty() || long || text.chars().any(char::is_control) {
                    return Err(PhoneRefusal::BadText);
                }
                (PROCLAIM_KEY.to_owned(), vec![name, text], None)
            }
            PhoneUse::Friend(friend) => {
                let friend = libretrv_store::AccountId(friend);
                let relation = store.friends().relation(account, friend)?;
                if friend == account || relation != Some(Relation::Friend) {
                    return Err(PhoneRefusal::NotAFriend);
                }
                let shown = store.friends().names(&[friend])?;
                let shown = shown
                    .into_iter()
                    .flatten()
                    .next()
                    .ok_or(PhoneRefusal::NotAFriend)?;
                let mark = data
                    .mark(broadcast.kind)
                    .map(|mark| (friend, mark.colour, mark.hours));
                (broadcast.key.clone(), vec![name, shown], mark)
            }
            PhoneUse::Club | PhoneUse::PvpPortal => return Err(PhoneRefusal::NotServed),
        };
        let cooldown = Duration::from_secs(data.phones.cooldown_s);
        if let Some(shouts) = &self.shouts
            && !shouts.phone_ready(account, cooldown, Instant::now())
        {
            return Err(PhoneRefusal::TooSoon);
        }
        let starter = self.entry.starter_items();
        let change = self
            .registry
            .take_items(store, account, kind, at, 1, &starter);
        let change = change.map_err(|error| {
            debug!(session = %session, %error, "a phone not taken");
            PhoneRefusal::NotHeld
        })?;
        self.route(change.events, None);
        info!(session = %session, kind = broadcast.kind, "a phone's line told");
        self.shout(Shout::Phone {
            sender: account,
            key,
            colour: broadcast.packed_colour(),
            args,
            mark,
        });
        Ok(())
    }
}

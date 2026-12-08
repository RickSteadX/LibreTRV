//! Titles and name colours (docs/flows.md, "Titles").
//!
//! The world's `TitleService` lists every title (`protocol::TITLE_SERVICE_COMPONENT`); a player's
//! own 0x80A lists those its account owns, as the store keeps them
//! ([`libretrv_store::Titles`]), and the prefix and suffix it wears, which the others see
//! (`crate::protocol::titles_body`). The Titles window sends, on 0x80A (field 4 = 1029, 0x80A's
//! index; FACT, each sender goes through the component it found by index 0x405):
//! - `EquipTitle (string id, int location)`, 1 prefix or 2 suffix, a title of either location
//!   asking which first (FACT `FUN_1401c29a0`, `FUN_1401654c0`);
//! - `UnequipTitle (string id, int location)` (FACT `FUN_1401c4840`, `FUN_1401661f0`);
//! - `SetFavorite (string id, bool)` (FACT `FUN_1401c3350`) and `SetSeen (string id)` once a new
//!   title is shown (FACT `FUN_1401c3520`).
//!
//! Each is kept and answered with the 0x80A it leaves: whole to the owner, the worn titles to the
//! others ([`super::super::content::PlayerBuilder::changes`]); the official answer is not
//! captured (INFERRED). A title the account does not own, or worn where its location does not
//! go, is refused and changes nothing.
//!
//! Name colours: the account's colours with their expiry go in the own section's field 25, the
//! one it prefers in field 29 (`SetPreferredNameColorType (int)`, FACT `FUN_140491960`); -1 the
//! default and 0 the staff colour, which the client offers at privilege 400 and up (FACT
//! `FUN_1401c2190`). Admins give and take both (`titles.grant`).
//!
//! Titles earned by play ([`WorldHost::earn_titles`]): a title whose service entry says its rule
//! grants it (`Title::earned`, 155 of the 653) is the player's once it meets the rule, tested as
//! the client tests a requirement (`libretrv_world::requirements`) with the kinds only the host
//! knows: `playermetric {0 low, 1 high, 2 KPlayerMetric, 3 mode}` the counter (FACT the 63 nodes:
//! `metric_enemykills_1` is metric 1, EnemyKills, from 1,000,000; the mode read as a bound's,
//! INFERRED), `entitlement` an entitlement the account holds, `privilegelevel` the account's
//! privilege at least, `hasnumbertitle` so many titles owned (`patron` the requirements' own). They
//! are tested at the first think after a join (so every title met before is given, the expertise
//! threads' too), when a counter crosses a title's threshold (each counter's next one joins the
//! badges' goals), and after what may meet a rule: a title given (`hastitle`), a mastery level, a
//! craft (professions), a collectable or a recipe earned. The answer is the 0x80A update, the
//! titles new (INFERRED: no capture holds an earned title).

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Instant;

use libretrv_content::tables::{
    Param, RecipeItem, Requirement, TitleBook, TitleItem, TitleLocation,
};
use libretrv_store::{
    AccountId, Actor, ItemRow, Store, StoreError, TitleRow, WORN_PREFIX, WORN_SUFFIX,
};
use libretrv_world::lootbox::draw_evenly;
use libretrv_world::{EntityId, GrantError, HeldTitles, SessionId};
use tracing::{debug, info, warn};

use super::progress::audit_progress;
use super::tally::SLOTS;
use super::{Delivery, Member, WorldHost};
use crate::protocol;
use crate::world::content::PlayerProfile;

/// How many times one test of a player's earned titles goes over them at most: a title given may
/// meet another's `hastitle` (the class titles' four meta titles), which the next pass gives.
const EARN_PASSES: usize = 4;

/// Where `profile_meta`'s `extra` keeps the name colour an account prefers; -1, none, without it.
pub(crate) const NAME_COLOUR_KEY: &str = "name_colour";
/// The privilege level from which the client offers the staff name colour, 0 (FACT
/// `FUN_1401c2190`).
const STAFF_PRIVILEGE: i64 = 400;
/// The highest `KPlayerTitleColorType`, `FishyBlue` (FACT, the exe's enum).
pub(crate) const LAST_NAME_COLOUR: i64 = 9;

/// Why a title or name-colour change was refused. Messages hold no name.
#[derive(Debug, thiserror::Error)]
pub(crate) enum TitleRefusal {
    #[error("the player is in no world")]
    NotInWorld,
    #[error("the world's title service has no such title")]
    Unknown,
    #[error("the account does not own the title")]
    NotOwned,
    #[error("the title is not worn there")]
    NotWorn,
    #[error("a title is worn as a prefix (1) or a suffix (2)")]
    BadLocation,
    #[error("the title does not go there")]
    WrongLocation,
    #[error("the account holds no such name colour, or it expired")]
    ColourNotHeld,
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// A member's titles and name colours, as the store keeps them.
#[derive(Clone, Debug, Default)]
pub(super) struct Held {
    titles: Vec<TitleRow>,
    /// Its name colours, each `(type, until)` in Unix milliseconds.
    colours: Vec<(i64, i64)>,
    /// The colour it prefers, -1 for none.
    preferred: i64,
}

impl Held {
    /// Whether it owns `title`.
    pub(super) fn owns(&self, title: &str) -> bool {
        self.titles.iter().any(|row| row.title == title)
    }

    /// What its requirements test (`libretrv_world::requirements`).
    fn tested(&self) -> HeldTitles {
        let ids = |worn: bool| -> BTreeSet<String> {
            let rows = self.titles.iter().filter(|row| !worn || row.worn != 0);
            rows.map(|row| row.title.clone()).collect()
        };
        HeldTitles {
            owned: ids(false),
            worn: ids(true),
        }
    }
}

/// The name colour an account prefers as its profile keeps it ([`NAME_COLOUR_KEY`]), -1 without
/// one.
#[derive(serde::Deserialize)]
#[serde(transparent)]
struct Preferred(i64);

impl Default for Preferred {
    fn default() -> Self {
        Self(protocol::NO_NAME_COLOUR)
    }
}

/// The store's worn bit of location `location`, 1 a prefix and 2 a suffix.
fn worn_bit(location: i64) -> Result<(i64, TitleLocation), TitleRefusal> {
    match location {
        1 => Ok((WORN_PREFIX, TitleLocation::Prefix)),
        2 => Ok((WORN_SUFFIX, TitleLocation::Suffix)),
        _ => Err(TitleRefusal::BadLocation),
    }
}

impl WorldHost {
    /// The titles of the hub entry's `TitleService`, read once per host.
    pub(super) fn read_titles(entry: &crate::world::content::HubEntry) -> TitleBook {
        let body = entry.service_component(protocol::TITLE_SERVICE_COMPONENT);
        let book = TitleBook::read(&body.unwrap_or_default());
        if book.is_empty() {
            warn!("the hub entry lists no title; titles cannot be worn");
        }
        book
    }

    /// `account`'s titles and name colours as the store keeps them; none, logged, when they do
    /// not read.
    pub(super) fn titles_at_join(&self, store: &mut Store, account: AccountId) -> Held {
        let titles = store.titles().list(account).unwrap_or_else(|error| {
            warn!(account = %account, %error, "the titles could not be read; it shows none");
            Vec::new()
        });
        let colours = store.titles().colours(account).unwrap_or_else(|error| {
            warn!(account = %account, %error, "the name colours could not be read; it shows none");
            Vec::new()
        });
        let Preferred(preferred) = self.stored_extra(store, account, NAME_COLOUR_KEY);
        Held {
            titles,
            colours,
            preferred,
        }
    }

    /// What libretrv-world's requirements test of `held` for `account`, from now on.
    pub(super) fn tell_titles(&mut self, account: AccountId, held: &Held) {
        self.registry.set_titles(account, held.tested());
    }

    /// The 0x80A of `held`: each title owned that the service lists, with its flags, and the
    /// prefix and suffix worn; empty, the client's defaults, for an account that owns none.
    fn titles_component(&self, held: &Held) -> Vec<u8> {
        let listed: Vec<_> = held
            .titles
            .iter()
            .filter_map(|row| Some((row, self.titles.get(&row.title)?)))
            .collect();
        if listed.is_empty() {
            return Vec::new();
        }
        let elements: Vec<Vec<u8>> = listed
            .iter()
            .map(|(row, title)| title.element(row.favorite, !row.seen))
            .collect();
        let worn = |bit: i64| {
            listed
                .iter()
                .find(|(row, _)| row.worn & bit != 0)
                .map_or("", |(row, _)| row.title.as_str())
        };
        protocol::titles_body(&elements, worn(WORN_PREFIX), worn(WORN_SUFFIX))
    }

    /// The titles component and name colours `session`'s player shows
    /// ([`crate::world::content::PlayerProfile::titles`]): the colours not yet expired.
    pub(super) fn shown_titles(
        &self,
        session: SessionId,
    ) -> (Vec<u8>, crate::world::content::NameColours) {
        let Some(held) = self.members.get(&session).map(|member| &member.titles) else {
            return (Vec::new(), (Vec::new(), protocol::NO_NAME_COLOUR));
        };
        let now = self.registry.wall_ms(Instant::now());
        let colours: Vec<(i64, i64)> = held
            .colours
            .iter()
            .copied()
            .filter(|(_, until)| *until > now)
            .collect();
        // A colour preferred that expired shows as none (ours).
        let preferred =
            if held.preferred > 0 && !colours.iter().any(|(of, _)| *of == held.preferred) {
                protocol::NO_NAME_COLOUR
            } else {
                held.preferred
            };
        (self.titles_component(held), (colours, preferred))
    }

    /// `session`'s player's titles read again from the store after `change`, told to the
    /// requirements, and its own client and the others shown what changed.
    fn retitle(
        &mut self,
        store: &mut Store,
        session: SessionId,
        change: impl FnOnce(&mut Store, AccountId) -> Result<(), TitleRefusal>,
    ) -> Result<(), TitleRefusal> {
        let account = self
            .members
            .get(&session)
            .ok_or(TitleRefusal::NotInWorld)?
            .account;
        let before = self.player_profile(store, session);
        change(store, account)?;
        self.titles_changed(store, session, before);
        Ok(())
    }

    /// Reads `session`'s player's titles again after a change and shows it what changed since
    /// `before`, its profile then.
    fn titles_changed(
        &mut self,
        store: &mut Store,
        session: SessionId,
        before: Option<PlayerProfile>,
    ) {
        let Some((account, entity)) = self.members.get(&session).map(|m| (m.account, m.entity))
        else {
            return;
        };
        let held = self.titles_at_join(store, account);
        self.tell_titles(account, &held);
        if let Some(member) = self.members.get_mut(&session) {
            member.titles = held;
        }
        if let (Some(before), Some(after)) = (before, self.player_profile(store, session)) {
            let ids = self.own_ids(entity);
            self.send_changes(session, &before, &ids, &after);
        }
        // A title given may meet another's rule.
        self.titles_due(session);
    }

    /// The title item `item` that `session`'s player holds, what its use gives; `None` for
    /// another item.
    pub(super) fn title_item_of(&self, session: SessionId, item: i64) -> Option<TitleItem> {
        let prefab = self.usable_prefab(session, item)?;
        self.registry
            .content()
            .items
            .get(&prefab)?
            .title_item
            .clone()
    }

    /// `session`'s player's use of its title item `item` with its interaction `counter`, which
    /// gives `given` (module docs): the titles it lacks of them, or one of those drawn, stored with
    /// the item's take in one commit, shown, then `OnSuccess`; `OnFailure` and the item kept when
    /// it lacks none (FACT `FUN_1405e81a0`). An item without the 0x812 those name gets neither: its
    /// refusal cancels the interaction, as a take the store refuses does.
    pub(super) fn use_title_item(
        &mut self,
        store: &mut Store,
        session: SessionId,
        (item, counter): (i64, i64),
        given: &TitleItem,
    ) {
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let (account, entity) = (member.account, member.entity);
        let held = u64::try_from(item)
            .ok()
            .and_then(|id| self.registry.inventory(session)?.usable(EntityId(id)));
        let Some((kind, at, _)) = held else {
            return;
        };
        let answer_to = (kind.index(), item);
        let lacked: Vec<String> = (given.titles.iter())
            .filter(|title| self.titles.get(title).is_some() && !member.titles.owns(title))
            .cloned()
            .collect();
        if lacked.is_empty() && given.answered {
            let refused = protocol::title_item_refused(entity.0, answer_to);
            self.deliver_frame(session, vec![refused], Delivery::Reliable);
            return;
        }
        if lacked.is_empty() {
            return self.cancel_interaction(session, entity, counter);
        }
        let picked = if given.one {
            let drawn = draw_evenly(&lacked, crate::admin::roll_seed());
            drawn.cloned().into_iter().collect()
        } else {
            lacked
        };
        let now = self.registry.wall_ms(Instant::now());
        let before = self.player_profile(store, session);
        let starter = self.entry.starter_items();
        let commit = |store: &mut Store, filled: &[ItemRow], emptied: &[(u32, u32)]| {
            let titles = (&picked[..], now);
            let stored = store
                .titles()
                .grant_with_items(account, titles, (filled, emptied));
            stored.map_err(|error| GrantError::World(error.into()))
        };
        match (self.registry).take_items_with(store, account, (kind, at, 1), &starter, commit) {
            Ok((change, _)) => {
                self.titles_changed(store, session, before);
                self.route(change.events, None);
                if given.answered {
                    let used = protocol::title_item_used(entity.0, answer_to, &picked);
                    self.deliver_frame(session, vec![used], Delivery::Reliable);
                }
                info!(account = %account, titles = picked.len(), "a title item used");
            }
            Err(error) => {
                debug!(session = %session, %error, "a title item not taken");
                self.cancel_interaction(session, entity, counter);
            }
        }
    }

    /// Gives `account` the titles of `titles` the service lists, shown to its player in a world
    /// (a title recipe's results, `super::unlocks`); one the service lacks is logged and left out.
    pub(super) fn give_titles(&mut self, store: &mut Store, account: AccountId, titles: &[String]) {
        let (listed, unlisted): (Vec<&String>, Vec<&String>) = titles
            .iter()
            .partition(|title| self.titles.get(title).is_some());
        if !unlisted.is_empty() {
            warn!(?unlisted, "titles the title service lacks, not given");
        }
        if listed.is_empty() {
            return;
        }
        let now = self.registry.wall_ms(Instant::now());
        let given = self.change_titles(store, account, |store| {
            for title in &listed {
                store.titles().grant(account, title, now)?;
            }
            Ok(())
        });
        if let Err(error) = given {
            warn!(account = %account, %error, "titles not given");
        }
    }

    /// Grants `session`'s player each title it meets and does not own whose rule grants it
    /// (module docs), pass after pass while one is new; how many it was given.
    pub(super) fn earn_titles(&mut self, store: &mut Store, session: SessionId) -> usize {
        let Some(account) = self.members.get(&session).map(|member| member.account) else {
            return 0;
        };
        let entitlements = store.wallets().entitlements(account);
        let entitlements = entitlements
            .inspect_err(|error| warn!(account = %account, %error, "entitlements did not read"))
            .unwrap_or_default();
        let owned_classes = store.profile().owned_classes(account).unwrap_or_default();
        let mut given = 0;
        for _ in 0..EARN_PASSES {
            let met = self.titles_met(session, &entitlements, &owned_classes);
            if met.is_empty() {
                break;
            }
            let now = self.registry.wall_ms(Instant::now());
            let granted = self.change_titles(store, account, |store| {
                for title in &met {
                    store.titles().grant(account, title, now)?;
                }
                Ok(())
            });
            if let Err(error) = granted {
                warn!(account = %account, %error, "earned titles not granted");
                break;
            }
            info!(account = %account, titles = met.len(), "titles earned");
            given += met.len();
        }
        given
    }

    /// The titles of the service whose rule grants them that `session`'s player meets and does
    /// not own (module docs).
    fn titles_met(
        &self,
        session: SessionId,
        entitlements: &BTreeSet<String>,
        owned_classes: &[String],
    ) -> Vec<String> {
        let Some(member) = self.members.get(&session) else {
            return Vec::new();
        };
        let content = Arc::clone(self.registry.content());
        let players = self.entry.players();
        let owned: BTreeSet<&str> = member
            .titles
            .titles
            .iter()
            .map(|row| row.title.as_str())
            .collect();
        let lacked = |result: &RecipeItem| {
            super::unlocks::lacks(&content, players, member, owned_classes, result)
        };
        let wall = self.registry.wall_ms(Instant::now());
        let (completed, tagged, objective) =
            super::golden_thread::player_tests(member, &content, wall);
        // A title's own nodes, else those every requirement trvd tests asks of the host.
        let host = |node: &Requirement| {
            earned_node(node, member, (entitlements, owned.len())).or_else(|| objective(node))
        };
        let tests: libretrv_world::crafting::RequirementTests<'_> = (&lacked, &completed, &tagged);
        let mastery = member.mastery.level;
        (self.titles.iter())
            .filter(|title| title.earned && !owned.contains(title.id.as_str()))
            .filter(|title| {
                title.requirement.as_ref().is_some_and(|rule| {
                    let rule = std::slice::from_ref(rule);
                    (self.registry).meets_with(session, rule, tests, (mastery, &host))
                })
            })
            .map(|title| title.id.clone())
            .collect()
    }

    /// Lowers `goals`, each counter's least target due next, to the threshold of each
    /// `playermetric` node of a title `session`'s player does not own whose rule grants it, where
    /// its counter is still below it: crossing it marks the player's titles due (module docs).
    pub(super) fn title_goals(&self, session: SessionId, goals: &mut [i64; SLOTS]) {
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let Some(values) = member.tally.as_ref().map(super::tally::Tally::values) else {
            return;
        };
        let owned: BTreeSet<&str> = member
            .titles
            .titles
            .iter()
            .map(|row| row.title.as_str())
            .collect();
        let earned = self
            .titles
            .iter()
            .filter(|t| t.earned && !owned.contains(t.id.as_str()));
        let mut nodes: Vec<&Requirement> = earned.filter_map(|t| t.requirement.as_ref()).collect();
        while let Some(node) = nodes.pop() {
            nodes.extend(&node.children);
            let Some((slot, low)) = counter_threshold(node) else {
                continue;
            };
            if let (Some(goal), Some(&value)) = (goals.get_mut(slot), values.get(slot))
                && value < low
            {
                *goal = (*goal).min(low);
            }
        }
    }

    /// Marks `session`'s player's titles due, tested at the next think (module docs).
    pub(super) fn titles_due(&mut self, session: SessionId) {
        let tally = self
            .members
            .get_mut(&session)
            .and_then(|m| m.tally.as_mut());
        tally.into_iter().for_each(|tally| tally.due = true);
    }

    /// Whether `session`'s player owns `title`.
    fn owns_title(&self, session: SessionId, title: &str) -> Result<&TitleRow, TitleRefusal> {
        let member = self.members.get(&session).ok_or(TitleRefusal::NotInWorld)?;
        let rows = &member.titles.titles;
        rows.iter()
            .find(|row| row.title == title)
            .ok_or(TitleRefusal::NotOwned)
    }

    /// `EquipTitle (title, location)` of `session`'s player (module docs).
    pub(crate) fn equip_title(
        &mut self,
        store: &mut Store,
        session: SessionId,
        title: &str,
        location: i64,
    ) -> Result<(), TitleRefusal> {
        let (bit, slot) = worn_bit(location)?;
        let goes = self
            .titles
            .get(title)
            .ok_or(TitleRefusal::Unknown)?
            .location;
        self.owns_title(session, title)?;
        if !goes.fits(slot) {
            return Err(TitleRefusal::WrongLocation);
        }
        self.retitle(store, session, |store, account| {
            store.titles().wear(account, bit, Some(title))?;
            Ok(())
        })
    }

    /// `UnequipTitle (title, location)` of `session`'s player (module docs).
    pub(crate) fn unequip_title(
        &mut self,
        store: &mut Store,
        session: SessionId,
        title: &str,
        location: i64,
    ) -> Result<(), TitleRefusal> {
        let (bit, _) = worn_bit(location)?;
        if self.owns_title(session, title)?.worn & bit == 0 {
            return Err(TitleRefusal::NotWorn);
        }
        self.retitle(store, session, |store, account| {
            store.titles().wear(account, bit, None)?;
            Ok(())
        })
    }

    /// The titles' `SetFavorite (title, on)` of `session`'s player (module docs).
    pub(crate) fn favorite_title(
        &mut self,
        store: &mut Store,
        session: SessionId,
        title: &str,
        on: bool,
    ) -> Result<(), TitleRefusal> {
        if self.owns_title(session, title)?.favorite == on {
            return Ok(());
        }
        self.retitle(store, session, |store, account| {
            store.titles().set_favorite(account, title, on)?;
            Ok(())
        })
    }

    /// `SetSeen (title)` of `session`'s player (module docs).
    pub(crate) fn see_title(
        &mut self,
        store: &mut Store,
        session: SessionId,
        title: &str,
    ) -> Result<(), TitleRefusal> {
        if self.owns_title(session, title)?.seen {
            return Ok(());
        }
        self.retitle(store, session, |store, account| {
            store.titles().set_seen(account, title)?;
            Ok(())
        })
    }

    /// `SetPreferredNameColorType (colour)` of `session`'s player (module docs): -1, the staff
    /// colour 0 at privilege 400 and up, or a colour it holds unexpired.
    pub(crate) fn prefer_name_colour(
        &mut self,
        store: &mut Store,
        session: SessionId,
        colour: i64,
    ) -> Result<(), TitleRefusal> {
        let member = self.members.get(&session).ok_or(TitleRefusal::NotInWorld)?;
        let now = self.registry.wall_ms(Instant::now());
        let held = &member.titles.colours;
        let allowed = match colour {
            protocol::NO_NAME_COLOUR => true,
            0 => member.privilege >= STAFF_PRIVILEGE,
            _ => held.iter().any(|&(of, until)| of == colour && until > now),
        };
        if !allowed {
            return Err(TitleRefusal::ColourNotHeld);
        }
        let account = member.account;
        self.retitle(store, session, |store, _| {
            store
                .profile()
                .set_extras(account, &[(NAME_COLOUR_KEY, &serde_json::json!(colour))])?;
            Ok(())
        })
    }

    /// A friend phone's mark on `account`'s name (`crate::broadcasts`): the name colour `colour`
    /// for `hours`, which it prefers from now on when it prefers none or one that expired (ours).
    pub(crate) fn mark_name(
        &mut self,
        store: &mut Store,
        account: AccountId,
        colour: i64,
        hours: u32,
    ) {
        let now = self.registry.wall_ms(Instant::now());
        let until = now.saturating_add(i64::from(hours) * 3_600_000);
        let Preferred(preferred) = self.stored_extra(store, account, NAME_COLOUR_KEY);
        let marked = self.change_titles(store, account, |store| {
            let held = store.titles().colours(account)?;
            let free = preferred == protocol::NO_NAME_COLOUR
                || (preferred > 0 && !held.iter().any(|&(of, at)| of == preferred && at > now));
            store.titles().grant_colour(account, colour, until)?;
            if free {
                let preferred = serde_json::json!(colour);
                store
                    .profile()
                    .set_extras(account, &[(NAME_COLOUR_KEY, &preferred)])?;
            }
            Ok(())
        });
        if let Err(error) = marked {
            warn!(account = %account, %error, "a phone's mark on a name was not kept");
        }
    }

    /// `change` of `account`'s titles in the store, then shown to its player when it is in a world
    /// of this host: what a grant of play goes through.
    pub(super) fn change_titles(
        &mut self,
        store: &mut Store,
        account: AccountId,
        change: impl FnOnce(&mut Store) -> Result<(), TitleRefusal>,
    ) -> Result<(), TitleRefusal> {
        let session = self
            .session_of_account(account)
            .filter(|session| self.members.contains_key(session));
        match session {
            Some(session) => self.retitle(store, session, |store, _| change(store)),
            None => change(store),
        }
    }

    /// An admin's change of `account`'s titles (`titles.grant`): `title` given or, with `remove`,
    /// taken (`all` for every title of the service), and the name colour `colour` given for
    /// `days` or taken; stored, audited and shown at once to its player in a world.
    ///
    /// # Errors
    ///
    /// The [`TitleRefusal`]: a title the service lacks, a colour outside 1 to 9.
    pub(crate) fn admin_titles(
        &mut self,
        store: &mut Store,
        actor: Actor,
        account: AccountId,
        (title, colour, remove): (Option<&str>, Option<(i64, u32)>, bool),
    ) -> Result<(), TitleRefusal> {
        let titles: Vec<String> = match title {
            Some("all") => self.titles.iter().map(|title| title.id.clone()).collect(),
            Some(title) if self.titles.get(title).is_some() => vec![title.to_owned()],
            Some(_) => return Err(TitleRefusal::Unknown),
            None => Vec::new(),
        };
        if colour.is_some_and(|(colour, _)| !(1..=LAST_NAME_COLOUR).contains(&colour)) {
            return Err(TitleRefusal::ColourNotHeld);
        }
        let now = self.registry.wall_ms(Instant::now());
        self.change_titles(store, account, |store| {
            for title in &titles {
                if remove {
                    store.titles().revoke(account, title)?;
                } else {
                    store.titles().grant(account, title, now)?;
                }
            }
            match colour {
                Some((colour, _)) if remove => {
                    store.titles().revoke_colour(account, colour)?;
                }
                Some((colour, days)) => {
                    let until = now.saturating_add(i64::from(days) * 86_400_000);
                    store.titles().grant_colour(account, colour, until)?;
                }
                None => {}
            }
            Ok(())
        })?;
        let what = if remove { "removed" } else { "granted" };
        let note = format!(
            "{what} {} title(s){}",
            titles.len(),
            colour.map_or(String::new(), |(colour, days)| format!(
                ", name colour {colour} for {days} day(s)"
            ))
        );
        audit_progress(store, actor, "titles.grant", account, &note);
        debug!(account = %account, %note, "an admin changed titles");
        Ok(())
    }

    /// `account`'s titles and name colours as the store keeps them, for an admin's report
    /// (`titles.list`, `titles.grant`).
    pub(crate) fn titles_report(
        &self,
        store: &mut Store,
        account: AccountId,
        label: libretrv_admin::results::AccountLabel,
    ) -> Result<libretrv_admin::results::TitlesReport, StoreError> {
        use libretrv_admin::results::{NameColourHeld, TitleHeld};
        let worn = |worn: i64| match worn {
            WORN_PREFIX => Some("prefix".to_owned()),
            WORN_SUFFIX => Some("suffix".to_owned()),
            0 => None,
            _ => Some("both".to_owned()),
        };
        let titles = store
            .titles()
            .list(account)?
            .into_iter()
            .map(|row| TitleHeld {
                worn: worn(row.worn),
                title: row.title,
                favorite: row.favorite,
                seen: row.seen,
            });
        let colours = store.titles().colours(account)?.into_iter();
        let colours = colours.map(|(colour, expires_at)| NameColourHeld { colour, expires_at });
        Ok(libretrv_admin::results::TitlesReport {
            account: label,
            online: self.session_of_account(account).is_some(),
            titles: titles.collect(),
            colours: colours.collect(),
            preferred: self
                .stored_extra::<Preferred>(store, account, NAME_COLOUR_KEY)
                .0,
        })
    }
}

/// The counter a `playermetric` node reads and its least value, for one of mode 0 (at least);
/// `None` for any other node.
fn counter_threshold(node: &Requirement) -> Option<(usize, i64)> {
    if node.kind != "playermetric" || int(node, 3).unwrap_or(0) != 0 {
        return None;
    }
    Some((usize::try_from(int(node, 2)?).ok()?, int(node, 0)?))
}

/// What the host says of `node` for `member` (module docs), the account holding `entitlements`
/// and `owned` titles; `None` for a type it does not test.
fn earned_node(
    node: &Requirement,
    member: &Member,
    (entitlements, owned): (&BTreeSet<String>, usize),
) -> Option<bool> {
    let at_least = |value: i64| int(node, 0).is_some_and(|least| value >= least);
    match node.kind.as_str() {
        "playermetric" => {
            let values = member.tally.as_ref().map(super::tally::Tally::values);
            let slot = int(node, 2).and_then(|metric| usize::try_from(metric).ok());
            let value = values.zip(slot).and_then(|(values, slot)| values.get(slot).copied());
            let (low, high) = (int(node, 0), int(node, 1));
            Some(value.is_some_and(|value| match (int(node, 3).unwrap_or(0), low, high) {
                (0, Some(low), _) => value >= low,
                (1, _, Some(high)) => value <= high,
                (2, Some(low), Some(high)) => (low..=high).contains(&value),
                _ => false,
            }))
        }
        "entitlement" => Some(node.fields.iter().any(|(_, param)| {
            matches!(param, Param::Text(key) if !key.is_empty() && entitlements.contains(key))
        })),
        "privilegelevel" => Some(at_least(member.privilege)),
        "hasnumbertitle" => Some(at_least(i64::try_from(owned).unwrap_or(i64::MAX))),
        _ => None,
    }
}

/// Field `at` of `node` as a whole number.
fn int(node: &Requirement, at: u64) -> Option<i64> {
    match node.param(at)? {
        Param::Int(value) => Some(*value),
        _ => None,
    }
}

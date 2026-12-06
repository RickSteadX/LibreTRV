//! A player's progression systems on the wire, the Star Chart among them; libretrv-world's
//! [`libretrv_world::progression`] keeps the rules.
//!
//! The Grand Orrery and the other benches carry 0x7EC (`Station::progression`); their interaction
//! stays unanswered and the client opens the window: 0x7EC's slot 27 (`FUN_140146000`) has the
//! acting player's 0x7E8 send `TouchProgressionSystem (system)` with the bench's f1 and open UI
//! 0x399 (FACT `FUN_140145a80`; INFERRED that slot 27 is the interaction's callback). The
//! window sends its requests on the own 0x7E8 (field 4 = 1012, [`ProgressionAsk`]); trvd answers
//! those of the systems data/progression.yaml names ([`served`]) and gives any other the
//! window's refresh alone, changing nothing (a `TouchProgressionSystem` of one gets nothing).
//!
//! - The first request of a served system makes its status (its creation roots held) and keeps it
//!   ([`PROGRESSION_KEY`]); a `TouchProgressionSystem` then gets the own 0x7E8 update and the
//!   refresh, as the authority does at a creation (FACT `FUN_1405e29b0`), and any later one
//!   nothing.
//! - An accepted `UnlockNode`, `Upgrade` or `RefundSystem` takes its cost and gives its refund in
//!   one change of the player's items, all or nothing ([`libretrv_world::Registry::exchange_items`]),
//!   its status kept in the same step; one frame then tells the containers, 0x7E8 f1 whole, the
//!   effects put on or ended (worn under [`libretrv_world::abilities::PROGRESSION_WORN`], to every
//!   player of the world), and `ClientRefreshProgressionUI`. The claims it pays follow as a
//!   reward of play's (`claims`), once each.
//! - A refused request and one trvd cannot read (a touch excepted) get the refresh alone (ours:
//!   the client hid its action button at the send, FACT `FUN_1401b2eb0`, and the refresh brings
//!   it back), with the 0x7E8 update first when the request made the status. A `ResetSystem` of a
//!   system of reset mode 1 (gearcrafting) is taken as an `UnlockNode` is, its key taken and the
//!   upgrades' effects ended (libretrv-world's rules).
//! - The tags of a held upgrade (`upgradeTags`) are what a `tags` requirement tests
//!   ([`holds_tag`]): gearcrafting's tier upgrades open the Crystal recipes of their tier.

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

use libretrv_admin::ProgressionAction;
use libretrv_codec::RawMessage;
use libretrv_content::tables::{Grant, RecipeItem};
use libretrv_store::{AccountId, Actor, Store, StoreError};
use libretrv_world::GrantError;
use libretrv_world::progression::{Change, Held, InWorld, Refusal, Status};
use libretrv_world::{ItemStack, SessionId, WorldContent};
use serde::Deserialize;
use tracing::{debug, info, warn};

use super::progress::audit_progress;
use super::{Delivery, WorldHost, unlocks};
use crate::protocol::{self, ProgressionShown};
use crate::world::content::Claiming;
pub(crate) use crate::world::net_event::ProgressionAsk;

const PROGRESSION_YAML: &str = include_str!("../../../../../data/progression.yaml");

/// Where `profile_meta`'s `extra` keeps an account's progression statuses, by system name
/// (libretrv-world's [`Status`]). An account without it has none.
pub(crate) const PROGRESSION_KEY: &str = "progression";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProgressionFile {
    served: Vec<String>,
}

/// Why trvd refused an admin's progression change (`progression.set`). Messages hold system
/// names and node ids only.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ProgressionRefused {
    /// A system the install lacks or trvd does not serve.
    #[error("trvd serves no progression system named {0}")]
    NotServed(String),
    /// A node the system's files do not hold for that action.
    #[error("the system has no node {0} to {1}")]
    NoNode(String, &'static str),
    /// A clear of a root the status holds from its creation, which every upgrade needs.
    #[error("{0} is a root held from the status's creation; it cannot be cleared")]
    Root(String),
    /// The store could not keep it; nothing changed.
    #[error(transparent)]
    Store(#[from] StoreError),
}

pub(super) fn served() -> &'static [String] {
    static DATA: LazyLock<ProgressionFile> =
        LazyLock::new(|| serde_norway::from_str(PROGRESSION_YAML).expect("data/progression.yaml"));
    &DATA.served
}

impl WorldHost {
    /// `account`'s statuses as the store keeps them ([`PROGRESSION_KEY`]), each of a system the
    /// install has, without the ids it no longer has (logged).
    pub(super) fn stored_progression(
        &self,
        store: &mut Store,
        account: AccountId,
    ) -> BTreeMap<String, Status> {
        let mut stored: BTreeMap<String, Status> =
            self.stored_extra(store, account, PROGRESSION_KEY);
        let systems = &self.registry.content().progression;
        stored.retain(|name, status| {
            let Some(system) = systems.get(name) else {
                warn!(
                    system = name,
                    "a stored progression status of a system the install lacks"
                );
                return false;
            };
            let dropped = status.retain_known(system);
            if dropped > 0 {
                warn!(
                    system = name,
                    dropped, "a stored progression status named ids the install lacks"
                );
            }
            true
        });
        stored
    }

    /// What `session`'s player wears of its progression statuses: each held upgrade that puts
    /// effects on, under [`libretrv_world::abilities::PROGRESSION_WORN`].
    pub(super) fn progression_worn(&self, session: SessionId) -> Vec<(u64, String)> {
        let Some(member) = self.members.get(&session) else {
            return Vec::new();
        };
        let systems = &self.registry.content().progression;
        let worn = (member.progression.iter())
            .filter_map(|(name, status)| Some(status.worn(systems.get(name)?)));
        let worn = worn.flatten();
        worn.map(|path| (libretrv_world::abilities::PROGRESSION_WORN, path))
            .collect()
    }

    /// `session`'s player's statuses as 0x7E8 shows them, by system name.
    pub(super) fn progression_shown(&self, session: SessionId) -> Vec<(String, ProgressionShown)> {
        let Some(member) = self.members.get(&session) else {
            return Vec::new();
        };
        let content = self.registry.content();
        let lacks = |_: &RecipeItem| None;
        let tagged = |tag: &str| holds_tag(content, member, tag);
        let holder = InWorld {
            registry: &self.registry,
            session,
            lacks: &lacks,
            tagged: &tagged,
            mastery: member.mastery.level,
        };
        let shown = member.progression.iter().filter_map(|(name, status)| {
            let system = content.progression.get(name)?;
            let shown = ProgressionShown {
                upgrades: status.upgrades.clone(),
                open: status.shown_open(system, &holder),
                upgrade_claims: status.upgrade_claims.clone(),
                unlock_claims: status.unlock_claims.clone(),
            };
            Some((name.clone(), shown))
        });
        shown.collect()
    }

    /// Sends `session`'s player the window's refresh alone: the answer to a request trvd could
    /// not read, as to a refused one (module docs).
    pub(crate) fn refresh_progression(&mut self, session: SessionId) {
        if let Some(member) = self.members.get(&session) {
            let refresh = protocol::refresh_progression(member.entity.0);
            self.deliver_frame(session, vec![refresh], Delivery::Reliable);
        }
    }

    /// `session`'s player's progression request `ask` of `system` (module docs).
    pub(crate) fn progression(
        &mut self,
        store: &mut Store,
        session: SessionId,
        system: &str,
        ask: &ProgressionAsk,
    ) {
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let (account, own) = (member.account, member.entity.0);
        let content = Arc::clone(self.registry.content());
        let chart =
            (content.progression.get(system)).filter(|_| served().iter().any(|s| s == system));
        let Some(chart) = chart else {
            debug!(
                system,
                ?ask,
                "a progression request of a system trvd does not serve"
            );
            if *ask != ProgressionAsk::Touch {
                let refresh = protocol::refresh_progression(own);
                self.deliver_frame(session, vec![refresh], Delivery::Reliable);
            }
            return;
        };
        let held = member.progression.get(system).cloned();
        let created = held.is_none();
        if !created && *ask == ProgressionAsk::Touch {
            return;
        }
        let status = held.unwrap_or_else(|| Status::new(chart));
        if created {
            self.keep_progression(session, system, status.clone());
            let kept = self.progression_statuses(session);
            if let Err(error) = self.store_extra(store, account, PROGRESSION_KEY, &kept) {
                warn!(%error, system, "a new progression status not stored; it lasts until the leave");
            }
            info!(account = %account, system, "a progression status made");
        }
        let change = match self.decide(store, session, chart, &status, ask) {
            Ok(change) => match self.pay_progression(store, account, session, system, &change) {
                Ok(held) => Some((change, held)),
                Err(error) => {
                    debug!(%error, system, ?ask, "a progression request's items did not go");
                    None
                }
            },
            Err(refusal) => {
                debug!(?refusal, system, ?ask, "a progression request refused");
                self.count_refused(&refusal);
                None
            }
        };
        // A refusal, or an exchange that failed: the status the request made, then the refresh.
        let Some((change, held)) = change else {
            let mut frame: Vec<RawMessage> = Vec::new();
            if created {
                frame.extend(self.progression_update(session, own));
            }
            frame.push(protocol::refresh_progression(own));
            self.deliver_frame(session, frame, Delivery::Reliable);
            return;
        };
        // One frame: the containers, 0x7E8, the effects, the refresh.
        self.end_pass();
        self.pass = Some(BTreeMap::new());
        self.route(held.events, None);
        self.keep_progression(session, system, change.status.clone());
        let update = self.progression_update(session, own);
        self.deliver_frame(session, update.into_iter().collect(), Delivery::Reliable);
        self.rewear(session);
        let refresh = protocol::refresh_progression(own);
        self.deliver_frame(session, vec![refresh], Delivery::Reliable);
        self.end_pass();
        info!(account = %account, system, ?ask, "a progression request taken");
        self.count_progression(session, ask);
        if !change.pay.is_empty() {
            match self.give_claim(store, account, &change.pay, Claiming::Items, &[]) {
                Ok(gave) => self.tell_gave(account, gave),
                Err(error) => warn!(?error, system, "a progression request's claims not paid"),
            }
        }
    }

    /// What the rules make of `ask` on `status` for `session`'s player (module docs).
    fn decide(
        &self,
        store: &mut Store,
        session: SessionId,
        system: &libretrv_content::tables::ProgressionSystem,
        status: &Status,
        ask: &ProgressionAsk,
    ) -> Result<Change, Refusal> {
        let member = self.members.get(&session).ok_or(Refusal::Unknown)?;
        let owned = store
            .profile()
            .owned_classes(member.account)
            .unwrap_or_default();
        let (content, players) = (self.registry.content(), self.entry.players());
        let lacks = |result: &RecipeItem| unlocks::lacks(content, players, member, &owned, result);
        let tagged = |tag: &str| holds_tag(content, member, tag);
        let holder = InWorld {
            registry: &self.registry,
            session,
            lacks: &lacks,
            tagged: &tagged,
            mastery: member.mastery.level,
        };
        match ask {
            // A first touch: the status it made, as it is.
            ProgressionAsk::Touch => Ok(Change {
                status: status.clone(),
                ..Change::default()
            }),
            ProgressionAsk::Unlock(node) => status.unlock(system, node, &holder),
            ProgressionAsk::Upgrade(node) => status.upgrade(system, node, &holder),
            ProgressionAsk::Downgrade(node) => status.client_downgrade(system, node),
            ProgressionAsk::Refund => status.refund(system, &holder),
            ProgressionAsk::Reset => status.reset(system, &holder),
        }
    }

    /// Takes `change`'s cost and gives its refund to `account`'s player, its status of `system`
    /// stored in the same transaction as the player's slots; nothing changes on an error.
    fn pay_progression(
        &mut self,
        store: &mut Store,
        account: AccountId,
        session: SessionId,
        system: &str,
        change: &Change,
    ) -> Result<libretrv_world::HeldChange, GrantError> {
        let mut kept = self.progression_statuses(session);
        kept.insert(system.to_owned(), change.status.clone());
        let kept = serde_json::to_value(&kept).unwrap_or_default();
        let give: Vec<ItemStack> = (change.give.iter())
            .map(|given| {
                ItemStack::new(
                    &given.prefab,
                    u32::try_from(given.count).unwrap_or(u32::MAX),
                )
            })
            .collect();
        let starter = self.entry.starter_items();
        let commit = |store: &mut Store, filled: &[_], emptied: &[_]| {
            let extras = [(PROGRESSION_KEY, &kept)];
            let stored =
                (store.profile()).set_extras_with_items(account, &extras, (filled, emptied));
            stored.map_err(|error| GrantError::World(error.into()))
        };
        let (held, ()) = self.registry.exchange_items(
            store,
            account,
            (&change.take, &give),
            &starter,
            commit,
        )?;
        Ok(held)
    }

    /// `account`'s progression statuses (`progression.show`): whether its player is in a world,
    /// and each status by system name.
    pub(crate) fn admin_progression(
        &self,
        store: &mut Store,
        account: AccountId,
    ) -> (bool, BTreeMap<String, Status>) {
        match self.admin_session(account) {
            Some(session) => (true, self.progression_statuses(session)),
            None => (false, self.stored_progression(store, account)),
        }
    }

    /// An admin's `progression.set` on `account` by `actor`: `node` of `system` unlocked, upgraded
    /// or cleared, the status made with its roots first, nothing taken, given back or paid;
    /// stored and audited, and a player in a world shown it at once as a request's change is
    /// (module docs). Returns whether it was in a world.
    ///
    /// # Errors
    ///
    /// The [`ProgressionRefused`]; nothing changed then.
    pub(crate) fn admin_set_progression(
        &mut self,
        store: &mut Store,
        actor: Actor,
        account: AccountId,
        (system, node, action): (&str, &str, ProgressionAction),
    ) -> Result<bool, ProgressionRefused> {
        let chart = (self.registry.content().progression.get(system))
            .filter(|_| served().iter().any(|s| s == system))
            .ok_or_else(|| ProgressionRefused::NotServed(system.to_owned()))?;
        let session = self.admin_session(account);
        let mut kept = match session {
            Some(session) => self.progression_statuses(session),
            None => self.stored_progression(store, account),
        };
        let held = kept.get(system).cloned();
        let status = admin_change(
            chart,
            held.unwrap_or_else(|| Status::new(chart)),
            node,
            action,
        )?;
        kept.insert(system.to_owned(), status.clone());
        self.store_extra(store, account, PROGRESSION_KEY, &kept)?;
        if let Some(session) = session {
            self.keep_progression(session, system, status);
            let own = self.members.get(&session).map(|member| member.entity.0);
            if let Some(own) = own {
                self.end_pass();
                self.pass = Some(BTreeMap::new());
                let update = self.progression_update(session, own);
                self.deliver_frame(session, update.into_iter().collect(), Delivery::Reliable);
                self.rewear(session);
                let refresh = protocol::refresh_progression(own);
                self.deliver_frame(session, vec![refresh], Delivery::Reliable);
                self.end_pass();
            }
        }
        let note = format!("{system} {node}: {action:?}");
        audit_progress(store, actor, "progression.set", account, &note);
        Ok(session.is_some())
    }

    /// The session of `account`'s player while it is in a world.
    fn admin_session(&self, account: AccountId) -> Option<SessionId> {
        let session = self.session_of_account(account);
        session.filter(|session| self.registry.world_of(*session).is_some())
    }

    fn progression_statuses(&self, session: SessionId) -> BTreeMap<String, Status> {
        let member = self.members.get(&session);
        member
            .map(|member| member.progression.clone())
            .unwrap_or_default()
    }

    /// Keeps `status` as `session`'s player's status of `system`.
    fn keep_progression(&mut self, session: SessionId, system: &str, status: Status) {
        if let Some(member) = self.members.get_mut(&session) {
            member.progression.insert(system.to_owned(), status);
        }
    }

    /// The own update of 0x7E8 of `session`'s player, whose entity is `own`.
    fn progression_update(&self, session: SessionId, own: u64) -> Option<RawMessage> {
        let shown = self.progression_shown(session);
        match protocol::progression_delta(&shown) {
            Ok(delta) => Some(protocol::delta_update(own, &delta)),
            Err(error) => {
                warn!(%error, "the progression update could not be built");
                None
            }
        }
    }
}

/// What `member`'s held upgrades in the systems trvd serves grant the world
/// ([`libretrv_world::progression::Held`]): their tags and their effects' paths.
pub(super) fn held_grants(content: &WorldContent, member: &super::Member) -> Held {
    let mut held = Held::default();
    for upgrade in held_upgrades(content, member) {
        match &upgrade.grant {
            Grant::Tags(tags) => held
                .tags
                .extend(tags.iter().map(|tag| tag.to_ascii_lowercase())),
            Grant::Effects(effects) => held.effects.extend(effects.iter().cloned()),
            _ => {}
        }
    }
    held
}

/// The upgrades `member` holds in the served systems.
fn held_upgrades<'c>(
    content: &'c WorldContent,
    member: &'c super::Member,
) -> impl Iterator<Item = &'c libretrv_content::tables::Upgrade> {
    let systems = (member.progression.iter())
        .filter(|(name, _)| served().iter().any(|served| served == *name))
        .filter_map(|(name, status)| Some((content.progression.get(name)?, status)));
    systems.flat_map(|(system, status)| {
        (status.upgrades.iter()).filter_map(|id| system.upgrades.get(id))
    })
}

/// Whether `member`'s player holds `tag`: an upgrade it holds in a system trvd serves gives it
/// (`upgradeTags`, [`Grant::Tags`]; module docs).
pub(super) fn holds_tag(content: &WorldContent, member: &super::Member, tag: &str) -> bool {
    held_upgrades(content, member).any(|upgrade| match &upgrade.grant {
        Grant::Tags(tags) => tags.iter().any(|held| held.eq_ignore_ascii_case(tag)),
        _ => false,
    })
}

/// `status` with an admin's `action` on `node` of `system` (`progression.set`): no gate, no cost
/// (an upgrade need not be open nor its parent held), but a creation root stays held.
fn admin_change(
    system: &libretrv_content::tables::ProgressionSystem,
    mut status: Status,
    node: &str,
    action: ProgressionAction,
) -> Result<Status, ProgressionRefused> {
    let missing = |what| Err(ProgressionRefused::NoNode(node.to_owned(), what));
    match action {
        ProgressionAction::Unlock if !system.nodes.contains_key(node) => return missing("unlock"),
        ProgressionAction::Unlock => {
            if !status.unlocked.iter().any(|held| held == node) {
                status.unlocked.push(node.to_owned());
            }
        }
        ProgressionAction::Upgrade if !system.upgrades.contains_key(node) => {
            return missing("upgrade");
        }
        ProgressionAction::Upgrade => {
            if !status.holds(node) {
                status.upgrades.push(node.to_owned());
            }
        }
        ProgressionAction::Clear => {
            if !system.nodes.contains_key(node) && !system.upgrades.contains_key(node) {
                return missing("clear");
            }
            if system.creation_roots().any(|root| root == node) {
                return Err(ProgressionRefused::Root(node.to_owned()));
            }
            status.unlocked.retain(|held| held != node);
            // It and the upgrades held under it end; their costs are not given back.
            if let Ok(change) = status.downgrade(system, node) {
                status = change.status;
            }
        }
    }
    Ok(status)
}

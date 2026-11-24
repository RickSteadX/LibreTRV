//! A player's subclasses on the wire (the subclass and star chart design, sections 2.1 and 4;
//! trove-world's [`trove_world::subclass`] keeps the rules).
//!
//! The Subclasses window sends `SetSubclass (int class, int subclass, bool force)` on 0x14 (field 4
//! = 10; FACT, `FUN_140643da0`), the class the active one and the force false. The game connection
//! asks [`WorldHost::check_subclass`] when it arrives and answers a refusal at once with
//! `OnSubclassChangeComplete (-1)`; an accepted one waits [`crate::world::EQUIP_ANSWER_DELAY`], as
//! an equip does (docs/research/client-crashes.md section 8), and then [`WorldHost::set_subclass`]
//! checks it again, keeps it in the store ([`SUBCLASSES_KEY`]) and answers it in one frame:
//! `OnSubclassChangeComplete (subclass)`, then the own update of what changed (0x14 with f8, and
//! for the active class the bar's subclass slot under a fresh id with its 0x84 binding at slot type
//! 34). Its stats go to every player of the world as a restat's do, then the passive's effects as
//! a worn item's (the subclass and star chart design, section 2.2).
//! A class switch names the new class's subclass in its reply ([`super::ClassSwitch::subclass`]).

use std::collections::BTreeMap;
use std::time::Instant;

use tracing::{info, warn};
use trove_codec::RawMessage;
use trove_store::{AccountId, Actor, Store, StoreError};
use trove_world::subclass::SubclassRefusal;
use trove_world::{ClassId, SessionId};

use super::progress::audit_progress;
use super::{Delivery, WorldHost, class_switch_update};
use crate::protocol;

/// Where `profile_meta`'s `extra` keeps an account's subclasses: class wire number to subclass
/// wire number. An account without it has none.
pub(crate) const SUBCLASSES_KEY: &str = "subclasses";

/// Why troved refused a subclass. Messages hold class numbers and names only.
#[derive(Debug, thiserror::Error)]
pub(crate) enum SubclassRefused {
    /// A class number the numbering lacks.
    #[error("class number {0} has no class")]
    UnknownNumber(i64),
    /// A class name the class table lacks.
    #[error("no class is named {0}")]
    UnknownName(String),
    /// trove-world's rules refuse it.
    #[error(transparent)]
    Refused(#[from] SubclassRefusal),
    /// The store could not keep it; nothing changed.
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl WorldHost {
    /// `account`'s subclasses as the store keeps them ([`SUBCLASSES_KEY`]), as trove-world's
    /// classes; an entry the numbering lacks is left out.
    pub(super) fn stored_subclasses(
        &self,
        store: &mut Store,
        account: AccountId,
    ) -> BTreeMap<ClassId, ClassId> {
        let stored: BTreeMap<i64, i64> = self.stored_extra(store, account, SUBCLASSES_KEY);
        let class = |wire| self.classes.class(wire);
        let classes = stored.into_iter();
        (classes.filter_map(|(of, sub)| Some((class(of)?, class(sub)?)))).collect()
    }

    /// The subclasses of `session`'s player, by wire number, as its profile shows them.
    pub(super) fn wire_subclasses(&self, session: SessionId) -> BTreeMap<i64, i64> {
        let wire = |class| self.classes.wire(class);
        let held = self.registry.subclasses(session).into_iter().flatten();
        (held.filter_map(|(of, sub)| Some((wire(*of)?, wire(*sub)?)))).collect()
    }

    /// Whether the `SetSubclass` of `session`'s player asking `wires` (class and subclass) would be
    /// taken at `now` (module docs).
    ///
    /// # Errors
    ///
    /// The [`SubclassRefused`].
    pub(crate) fn check_subclass(
        &self,
        store: &mut Store,
        session: SessionId,
        wires: (i64, i64),
        now: Instant,
    ) -> Result<(), SubclassRefused> {
        let asked = self.subclass_classes(wires)?;
        Ok(self.registry.check_subclass(store, session, asked, now)?)
    }

    /// Takes the `SetSubclass` of `session`'s player asking `wires` at `now`, checked again
    /// ([`WorldHost::check_subclass`]): applied, stored and told (module docs; a store that
    /// cannot keep it leaves it until the leave). Returns the player's frame, which its connection
    /// sends.
    ///
    /// # Errors
    ///
    /// The [`SubclassRefused`]; nothing changed then.
    pub(crate) fn set_subclass(
        &mut self,
        store: &mut Store,
        session: SessionId,
        wires: (i64, i64),
        now: Instant,
    ) -> Result<Vec<RawMessage>, SubclassRefused> {
        let asked = self.subclass_classes(wires)?;
        self.registry.check_subclass(store, session, asked, now)?;
        let account = self.account_of(session)?;
        let (before, entity) = self.shown_now(store, session);
        let events = self.registry.set_subclass(store, session, asked, now)?;
        // Kept once applied, from what the player now holds, as `admin_subclass` keeps it.
        let kept = self.wire_subclasses(session);
        if let Err(error) = self.store_extra(store, account, SUBCLASSES_KEY, &kept) {
            warn!(account = %account, %error, "a subclass was not stored; it lasts until the leave");
        }
        info!(account = %account, class = wires.0, subclass = wires.1, "subclass chosen");
        let mut frame = vec![protocol::subclass_reply(entity, wires.1)];
        frame.extend(self.subclass_told(store, session, before));
        self.route(events, None);
        self.rewear(session);
        self.subclass_badges_due(session);
        Ok(frame)
    }

    /// An admin's subclass `subclass` of `class` for `account`'s player, by file stem, `None` to
    /// clear it (`subclass.set`): checked only for both owned and the subclass not the class
    /// itself, stored, audited, and shown at once to a player in a world (its 0x14 and stats).
    /// Returns whether it was in a world.
    ///
    /// # Errors
    ///
    /// The [`SubclassRefused`]; nothing changed then.
    pub(crate) fn admin_subclass(
        &mut self,
        store: &mut Store,
        actor: Actor,
        account: AccountId,
        (class, subclass): (&str, Option<&str>),
    ) -> Result<bool, SubclassRefused> {
        let named = |key: &str| {
            let catalog = &self.registry.content().classes;
            let found = catalog.by_key(key).map(|entry| entry.id);
            let found = found.and_then(|id| Some((id, self.classes.wire(id)?)));
            found.ok_or_else(|| SubclassRefused::UnknownName(key.to_owned()))
        };
        let (class_id, wire) = named(class)?;
        let sub = subclass.map(named).transpose()?;
        let session = self
            .session_of_account(account)
            .filter(|session| self.registry.world_of(*session).is_some());
        let mut kept: BTreeMap<i64, i64> = self.stored_extra(store, account, SUBCLASSES_KEY);
        match sub {
            Some((_, sub)) => kept.insert(wire, sub),
            None => kept.remove(&wire),
        };
        match session {
            Some(session) => {
                let (before, _) = self.shown_now(store, session);
                let sub = sub.map(|(id, _)| id);
                let events = self
                    .registry
                    .assign_subclass(store, session, class_id, sub)?;
                if let Err(error) = self.store_extra(store, account, SUBCLASSES_KEY, &kept) {
                    warn!(account = %account, %error, "a subclass was not stored; it lasts until the leave");
                }
                let own = self.subclass_told(store, session, before);
                self.deliver_frame(session, own, Delivery::Reliable);
                self.route(events, None);
                self.rewear(session);
                self.subclass_badges_due(session);
            }
            None => {
                let owned = store.profile().owned_classes(account)?;
                let owns = |key: &str| owned.iter().any(|held| held.eq_ignore_ascii_case(key));
                let refused = |refusal| Err(SubclassRefused::Refused(refusal));
                if let Some(missing) = [Some(class), subclass]
                    .into_iter()
                    .flatten()
                    .find(|key| !owns(key))
                {
                    return refused(SubclassRefusal::NotOwned(named(missing)?.0));
                }
                if subclass == Some(class) {
                    return refused(SubclassRefusal::ItsOwn);
                }
                self.store_extra(store, account, SUBCLASSES_KEY, &kept)?;
            }
        }
        let note = format!("class {class}: subclass {}", subclass.unwrap_or("none"));
        audit_progress(store, actor, "subclass.set", account, &note);
        Ok(session.is_some())
    }

    /// The trove-world classes of `wires`, a class and a subclass.
    fn subclass_classes(
        &self,
        (class, sub): (i64, i64),
    ) -> Result<(ClassId, ClassId), SubclassRefused> {
        let of = |wire| {
            self.classes
                .class(wire)
                .ok_or(SubclassRefused::UnknownNumber(wire))
        };
        Ok((of(class)?, of(sub)?))
    }

    /// The account of `session`'s player.
    fn account_of(&self, session: SessionId) -> Result<AccountId, SubclassRefused> {
        let member = self.members.get(&session);
        let account = member.map(|member| member.account);
        account.ok_or(SubclassRefused::Refused(SubclassRefusal::World(
            trove_world::WorldError::UnknownSession(session),
        )))
    }

    /// `session`'s player as its own entity shows it now, with its entity id, before a change.
    fn shown_now(
        &self,
        store: &mut Store,
        session: SessionId,
    ) -> (Option<crate::world::content::PlayerProfile>, u64) {
        let entity = self
            .members
            .get(&session)
            .map_or(0, |member| member.entity.0);
        (self.player_profile(store, session), entity)
    }

    /// The own update of what a subclass change changed of `session`'s player from `before`
    /// ([`crate::world::content::HubEntry::changes`]), and the others' view of it sent to its
    /// world mates; none without a profile.
    fn subclass_told(
        &mut self,
        store: &mut Store,
        session: SessionId,
        before: Option<crate::world::content::PlayerProfile>,
    ) -> Vec<RawMessage> {
        let Some(member) = self.members.get(&session) else {
            return Vec::new();
        };
        let entity = member.entity;
        let (Some(before), Some(after)) = (before, self.player_profile(store, session)) else {
            warn!("a subclass change without the player's profile; nobody gets its update");
            return Vec::new();
        };
        let before_ids = self.own_ids(entity);
        let renewed = self.entry.renewed_roles(&before, &after);
        self.renew(session, renewed);
        let after_ids = self.own_ids(entity);
        let changes = self.entry.changes(&before, &before_ids, &after, &after_ids);
        let changes = changes.unwrap_or_default();
        if !changes.others.is_empty() {
            let seen = class_switch_update(entity.0, changes.others);
            for mate in self.world_mates(session) {
                self.deliver_frame(mate, vec![seen.clone()], Delivery::Reliable);
            }
        }
        if changes.own.is_empty() {
            return Vec::new();
        }
        vec![class_switch_update(entity.0, changes.own)]
    }
}

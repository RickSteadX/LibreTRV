//! A player's subclasses on the wire; libretrv-world's [`libretrv_world::subclass`] keeps the rules.
//!
//! The Subclasses window sends `SetSubclass (int class, int subclass, bool force)` on 0x14 (field 4
//! = 10; FACT, `FUN_140643da0`), the class the active one and the force false. The game connection
//! asks [`WorldHost::check_subclass`] when it arrives and answers a refusal at once with
//! `OnSubclassChangeComplete (-1)`; an accepted one waits [`crate::world::EQUIP_ANSWER_DELAY`], as
//! an equip does (docs/research/client-crashes.md section 8), and then [`WorldHost::set_subclass`]
//! checks it again, keeps it in the store ([`SUBCLASSES_KEY`]) and answers it in one frame:
//! `OnSubclassChangeComplete (subclass)`, then one own update of what changed, in the official
//! answer's order (OBSERVED aw, 1 accepted change, 99 ms after the request): 0x194 the bar's
//! subclass slot under a fresh id, 0x84 its binding at slot type 34, 0x14 with f8, 0x102 the
//! passive's effects and 0x0E the stats ([`WorldHost::fold_own`]). The others get their view of
//! the stats and effects as a restat's and a worn item's.
//! A class switch names the new class's subclass in its reply ([`super::ClassSwitch::subclass`]).

use std::collections::BTreeMap;
use std::time::Instant;

use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Message, RawMessage};
use libretrv_entity::UpdateView;
use libretrv_store::{AccountId, Actor, Store, StoreError};
use libretrv_world::subclass::SubclassRefusal;
use libretrv_world::{ClassId, SessionId};
use tracing::{info, warn};

use super::progress::audit_progress;
use super::{Delivery, WorldHost, class_switch_update};
use crate::protocol;

/// Where `profile_meta`'s `extra` keeps an account's subclasses: class wire number to subclass
/// wire number. An account without it has none.
pub(crate) const SUBCLASSES_KEY: &str = "subclasses";

/// Why trvd refused a subclass. Messages hold class numbers and names only.
#[derive(Debug, thiserror::Error)]
pub(crate) enum SubclassRefused {
    /// A class number the numbering lacks.
    #[error("class number {0} has no class")]
    UnknownNumber(i64),
    /// A class name the class table lacks.
    #[error("no class is named {0}")]
    UnknownName(String),
    /// libretrv-world's rules refuse it.
    #[error(transparent)]
    Refused(#[from] SubclassRefusal),
    /// The store could not keep it; nothing changed.
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl WorldHost {
    /// `account`'s subclasses as the store keeps them ([`SUBCLASSES_KEY`]), as libretrv-world's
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
        let mut own = self.subclass_told(store, session, before);
        own.extend(self.fold_own(session, entity, |host| {
            host.route(events, None);
            host.rewear(session);
        }));
        let mut frame = vec![protocol::subclass_reply(entity, wires.1)];
        frame.extend((!own.is_empty()).then(|| class_switch_update(entity, own)));
        self.subclass_badges_due(session);
        self.adventure_event(session, &libretrv_world::adventures::Event::Subclass);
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
                let entity = self.members.get(&session).map_or(0, |m| m.entity.0);
                let mut own = self.subclass_told(store, session, before);
                own.extend(self.fold_own(session, entity, |host| {
                    host.route(events, None);
                    host.rewear(session);
                }));
                if !own.is_empty() {
                    let update = class_switch_update(entity, own);
                    self.deliver_frame(session, vec![update], Delivery::Reliable);
                }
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

    /// The libretrv-world classes of `wires`, a class and a subclass.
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

    fn account_of(&self, session: SessionId) -> Result<AccountId, SubclassRefused> {
        let member = self.members.get(&session);
        let account = member.map(|member| member.account);
        account.ok_or(SubclassRefused::Refused(SubclassRefusal::World(
            libretrv_world::WorldError::UnknownSession(session),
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

    /// The own components of what a subclass change changed of `session`'s player from `before`
    /// ([`crate::world::content::HubEntry::changes`]), and the others' view of it sent to its
    /// world mates; none without a profile.
    fn subclass_told(
        &mut self,
        store: &mut Store,
        session: SessionId,
        before: Option<crate::world::content::PlayerProfile>,
    ) -> Vec<(u64, Vec<u8>)> {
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
            self.deliver_to_mates(session, &[seen], Delivery::Reliable);
        }
        changes.own
    }

    /// Runs `routes` as a pass of its own and takes out of it the updates of `session`'s own
    /// entity `entity` ([`WorldHost::begin_fold`], [`WorldHost::end_fold`]).
    pub(super) fn fold_own(
        &mut self,
        session: SessionId,
        entity: u64,
        routes: impl FnOnce(&mut Self),
    ) -> Vec<(u64, Vec<u8>)> {
        self.begin_fold();
        routes(self);
        self.end_fold(session, entity)
    }

    /// Starts a pass of its own ([`WorldHost::end_pass`]) whose own updates [`WorldHost::end_fold`]
    /// takes.
    pub(super) fn begin_fold(&mut self) {
        self.end_pass();
        self.pass = Some(BTreeMap::new());
    }

    /// Takes out of the pass [`WorldHost::begin_fold`] started the updates of `session`'s own
    /// entity `entity`: their component records, in the order they came, for the one update the
    /// official answer of a change sends them in (OBSERVED aw: the answers of a `SetSubclass` and
    /// of a `SetClass` each held the effects 0x102 and the stats 0x0E in the update of the bar,
    /// the bindings and the class; [`class_switch_update`] orders them). An update of the
    /// cooldowns 0x112 stays apart, as the switch's came 0.85 s later in one of its own
    /// (OBSERVED aw). The rest of the pass goes as it would. The client applies a run's records
    /// one by one (FACT `FUN_1408c5f30`), so two of one component stay two.
    pub(super) fn end_fold(&mut self, session: SessionId, entity: u64) -> Vec<(u64, Vec<u8>)> {
        let mut records = Vec::new();
        if let Some(held) = self.pass.as_mut().and_then(|pass| pass.get_mut(&session)) {
            held.world
                .retain(|(message, _)| match own_records(message, entity) {
                    Some(found) => {
                        records.extend(found);
                        false
                    }
                    None => true,
                });
        }
        self.end_pass();
        records
    }
}

/// The cooldowns component, whose updates a fold leaves apart ([`WorldHost::end_fold`]).
const COOLDOWNS: u64 = 0x112;

/// The component records of `message` when it is a `WORLD_ENTITY_UPDATE` of `entity` that holds
/// no cooldowns.
fn own_records(message: &RawMessage, entity: u64) -> Option<Vec<(u64, Vec<u8>)>> {
    if message.type_id != wire::WorldEntityUpdate::TYPE_ID {
        return None;
    }
    let id = message.field(0)?.value.as_int()?;
    if u64::try_from(id).ok()? != entity {
        return None;
    }
    let run = message.field(1)?.value.as_bytes()?;
    let view = UpdateView::parse_lenient(run).ok()?;
    let records = view.components();
    if records.iter().any(|c| c.wire() == COOLDOWNS) {
        return None;
    }
    Some(
        records
            .iter()
            .map(|c| (c.wire(), c.body().to_vec()))
            .collect(),
    )
}

//! An admin's change of a class's progress (`xp.grant`, `level.set`).
//!
//! [`WorldHost::change_progress`] gives a class of an account's player experience
//! ([`ProgressChange::Gain`], levels gained as a kill's are) or sets its level
//! ([`ProgressChange::SetLevel`], up or down, no experience into it). A player in a world sees it
//! as it sees a kill's, in a kill's forms (OBSERVED, s8-combat section 4): `GrantExperience`, then
//! `ApplyLevelUpEffects` after a level up, then what the new level changes in place
//! ([`HubEntry::changes`]), every other item kept with its id; a level going down is ours.
//!
//! # TRV mastery
//!
//! [`WorldHost::change_mastery`] gives an account's player TRV mastery experience or sets its
//! mastery level against the install's track (`libretrv_world::progress::Mastery`). The store keeps
//! it in `profile_meta`'s `extra` ([`MASTERY_KEY`]); a player joins with it in its own entity's
//! 0x1C4 (`crate::world::content::MASTERY`, the others' view its level) and its power rank in its
//! stats (`libretrv_world::stats::Source::Mastery`). A player in a world gets, as the official
//! mastery grants came (OBSERVED forms): `GrantExperience` on 0x1C4's
//! index 226 ([`protocol::mastery_experience`]) when it gained, `ApplyLevelUpEffects` on 226
//! after a level up ([`protocol::mastery_level_up`], to the others too), then 0x1C4 whole (the
//! others its level when it changed), then the new stats and power rank. A player enters a world at
//! mastery 1 at least, as the official authority raises a 0 at the entry (FACT `FUN_1406f7120`;
//! [`WorldHost::stored_mastery`]); an admin's level 0 lasts until the next entry, 0x1C4 at the
//! client's defaults and no power rank meanwhile.
//!
//! Play pays mastery as the files do: each collectable a player earns
//! in play ([`WorldHost::collected_mastery`]), a badge's through `super::badges` alone, each class
//! level gained in play with its milestones and new level skins ([`WorldHost::class_mastery`]) and
//! each profession tier a craft passes ([`WorldHost::tier_mastery`]), each told with its source,
//! detail and name. An admin's grant is told under [`protocol::MASTERY_NO_SOURCE`]; its class
//! levels and skills pay nothing.
//!
//! A level reached for the first time pays its rewards' claims of credits and cubits
//! ([`WorldHost::pay_mastery`]); a player's levels before are paid at its next entry.

use libretrv_content::tables::{MasteryGrant, appearance_type, collection_type};
use libretrv_store::{AccountId, Actor, Store, StoreError};
use libretrv_world::progress::{MAX_LEVEL, Mastery, Progress, ProgressChange};
use libretrv_world::{ClassId, SessionId, WorldError};
use serde::{Deserialize, Serialize};
use tracing::{debug, error, info, warn};

use super::{Delivery, WorldHost, class_switch_update};
use crate::admin::audit;
use crate::protocol;
use crate::world::content::{Claiming, MASTERY, MasteryShown, PlayerProfile};

/// The key of `profile_meta`'s `extra` under which trvd keeps a player's TRV mastery:
/// `{level, xp, total}` ([`Mastery`]).
pub(crate) const MASTERY_KEY: &str = "mastery";

/// The key of `profile_meta`'s `extra` under which trvd keeps the highest mastery level whose
/// rewards it paid ([`WorldHost::pay_mastery`]).
pub(crate) const MASTERY_PAID_KEY: &str = "mastery_paid";

/// The key under which `profile_meta`'s `extra` keeps an account's privilege level, which an
/// admin sets (`account.privilege`); absent or 0, a player's (the entry's 100, OBSERVED).
pub(crate) const PRIVILEGE_KEY: &str = "privilege";

/// The privilege level of staff (FACT, docs/research/protocol-map/player-build.md section 1:
/// 400 or more); what `account.privilege staff` gives.
pub(crate) const STAFF_PRIVILEGE: i64 = 400;

/// The privilege level from which the client sends the extended `/club` commands (FACT
/// `FUN_140485b90`: above 999); what `account.privilege developer` gives.
pub(crate) const DEVELOPER_PRIVILEGE: i64 = 1000;

/// A player's privilege level, as the official entry gave it (OBSERVED: 100 in the hub and the
/// adventure worlds): what `account.privilege player` gives back.
pub(crate) const PLAYER_PRIVILEGE: i64 = 100;

/// The mastery source (`KMetaExperienceType`) of a class level gained: ClassLevel (FACT, the
/// client's name), detail the new level.
const CLASS_LEVEL_SOURCE: i64 = 8;

/// A class's milestones, each its level and source: ClassLevel20Milestone and ClassLevelMax (FACT,
/// the client's names), detail the level (ours).
const CLASS_MILESTONES: [(u32, i64); 2] = [(20, 9), (MAX_LEVEL, 10)];

/// The mastery source of a profession tier passed: ProfessionTier (FACT, the client's name), detail
/// the profession (ours).
const PROFESSION_TIER_SOURCE: i64 = 11;

/// A player's TRV mastery as the store keeps it ([`MASTERY_KEY`]), made sound when read
/// ([`Mastery::new`]).
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
struct StoredMastery {
    #[serde(default)]
    level: i64,
    #[serde(default)]
    xp: i64,
    #[serde(default)]
    total: i64,
}

impl StoredMastery {
    fn of(mastery: Mastery) -> Self {
        Self {
            level: i64::from(mastery.level),
            xp: i64::from(mastery.xp),
            total: i64::try_from(mastery.total).unwrap_or(i64::MAX),
        }
    }
}

/// What an admin's change of a player's TRV mastery did ([`WorldHost::change_mastery`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MasteryMade {
    /// Whether the player was in a world and saw it at once.
    pub(crate) online: bool,
    pub(crate) before: Mastery,
    pub(crate) after: Mastery,
    /// The experience that took it there, 0 when it went down.
    pub(crate) gained: u32,
    /// The power rank its level gives now.
    pub(crate) power_rank: i64,
    /// The track's highest level.
    pub(crate) max_level: u32,
    /// What the level before took to the next; `None` at the highest.
    pub(crate) needed_before: Option<u32>,
    /// What the level takes to the next; `None` at the highest.
    pub(crate) needed: Option<u32>,
}

/// What an admin's change of a class's progress did ([`WorldHost::change_progress`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProgressMade {
    /// The class's file stem.
    pub(crate) class: String,
    /// Whether it is the player's active class.
    pub(crate) active: bool,
    /// Whether the player was in a world and saw it at once.
    pub(crate) online: bool,
    pub(crate) before: Progress,
    pub(crate) after: Progress,
    /// The experience that took it there, 0 when it went down.
    pub(crate) gained: u32,
}

/// Why a class's progress was not changed. Messages hold no profile value.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ProgressRefusal {
    /// No class of the catalog has this file stem.
    #[error("no class is named {0:?}")]
    UnknownClass(String),
    /// libretrv-world refused.
    #[error(transparent)]
    World(#[from] WorldError),
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl WorldHost {
    /// `change` of the progress of `account`'s player in the class of file stem `class`, its
    /// active class without one (module docs), audited as `action` by `actor`.
    pub(crate) fn change_progress(
        &mut self,
        store: &mut Store,
        actor: Actor,
        action: &str,
        account: AccountId,
        class: Option<&str>,
        change: ProgressChange,
    ) -> Result<ProgressMade, ProgressRefusal> {
        let session = self
            .session_of_account(account)
            .filter(|session| self.registry.world_of(*session).is_some());
        let active = match session {
            Some(session) => self
                .active_class(session)
                .ok_or(WorldError::UnknownSession(session))?,
            None => self.registry.stored_class(store, account)?,
        };
        let catalog = &self.registry.content().classes;
        let class = match class {
            Some(name) => catalog
                .by_key(name)
                .map(|entry| entry.id)
                .ok_or_else(|| ProgressRefusal::UnknownClass(name.to_owned()))?,
            None => active,
        };
        let key = catalog
            .get(class)
            .map(|entry| entry.key.clone())
            .unwrap_or_default();
        let wire = self
            .classes
            .wire(class)
            .ok_or_else(|| ProgressRefusal::UnknownClass(key.clone()))?;
        let before = match session {
            Some(session) => self.registry.player_progress(session),
            None => Some(self.stored_progress(store, account)),
        }
        .and_then(|progress| progress.get(&class).copied())
        .unwrap_or_default();
        let (after, gained) = before.changed(change);
        match session {
            Some(session) => {
                let gain = matches!(change, ProgressChange::Gain(_));
                self.progress_told(store, session, class, wire, (before, after), (gained, gain));
                // An admin's change is stored at once, a kill's at the next flush.
                self.write_progress(store, Some(account));
            }
            None => self.store_progress(store, account, wire, after),
        }
        let note = format!(
            "class {key}: level {} xp {} to level {} xp {}",
            before.level, before.xp, after.level, after.xp
        );
        audit_progress(store, actor, action, account, &note);
        Ok(ProgressMade {
            class: key,
            active: class == active,
            online: session.is_some(),
            before,
            after,
            gained,
        })
    }

    /// The active class of `session`'s player; `None` when it is in no world.
    pub(super) fn active_class(&self, session: SessionId) -> Option<ClassId> {
        let world = self.registry.world_of(session)?;
        self.registry
            .instance(world)?
            .player(session)
            .map(|view| view.class)
    }

    /// `session`'s player's class `class` (wire number `wire`) went from `before` to `after`,
    /// `gained` experience: libretrv-world and the store keep it and the clients are told (module
    /// docs). Only a `gain` scores the boards; a level set starts their Paragon count anew.
    fn progress_told(
        &mut self,
        store: &mut Store,
        session: SessionId,
        class: ClassId,
        wire: i64,
        (before, after): (Progress, Progress),
        (gained, gain): (u32, bool),
    ) {
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let (account, entity) = (member.account, member.entity);
        let active = self.active_class(session) == Some(class);
        let shown_before = self.player_profile(store, session);
        let before_ids = self.own_ids(entity);
        let restat = match self.registry.set_class_progress(session, class, after) {
            Ok(events) => events,
            Err(error) => {
                error!(%error, "a class's progress could not be set");
                return;
            }
        };
        self.progress_later(account, wire, after);
        if gain {
            self.score(session, super::boards::Source::Xp, f64::from(gained));
        }
        let Some(profile) = self.player_profile(store, session) else {
            return;
        };
        self.count_paragon(session, &profile.progress, !gain);
        let mut own = Vec::new();
        if active && gained > 0 {
            own.push(protocol::grant_experience(entity.0, gained));
        }
        let level_changed = active && before.level != after.level;
        let up = level_changed && after.level > before.level;
        let mut seen = Vec::new();
        if up {
            let effects = protocol::apply_level_up_effects(entity.0, after.level);
            own.push(effects.clone());
            seen.push(effects);
        }
        let changes = match (&shown_before, level_changed) {
            (Some(shown_before), true) => {
                self.renew(session, self.entry.renewed_roles(shown_before, &profile));
                let ids = self.own_ids(entity);
                self.entry
                    .changes(shown_before, &before_ids, &profile, &ids)
            }
            _ => None,
        };
        match changes {
            Some(changes) => {
                if !changes.own.is_empty() {
                    own.push(class_switch_update(entity.0, changes.own));
                }
                if !changes.others.is_empty() {
                    seen.push(class_switch_update(entity.0, changes.others));
                }
            }
            None => {
                if let Some(body) = self.entry.class_progress(&profile) {
                    own.push(class_switch_update(
                        entity.0,
                        vec![(protocol::CLASS_COMPONENT, body)],
                    ));
                }
            }
        }
        self.deliver_frame(session, own, Delivery::Reliable);
        if !seen.is_empty() {
            self.deliver_to_mates(session, &seen, Delivery::Reliable);
        }
        if level_changed {
            self.keep_look(session);
            self.follow_level(store, session);
            info!(account = %account, "an admin changed a player's class level");
        }
        self.route(restat, None);
    }
}

impl WorldHost {
    /// `session`'s player's use of its experience coin `item` with its interaction `counter`
    /// ([`libretrv_world::Registry::use_experience_coin`]): `OnConsumed` on the coin's container,
    /// then the slot it left and its experience as a kill's ([`WorldHost::route_with_progress`]:
    /// `GrantExperience`, a level up's frames and the mastery its levels pay); a refused use
    /// cancels the interaction.
    pub(crate) fn use_experience_coin(
        &mut self,
        store: &mut Store,
        session: SessionId,
        item: i64,
        counter: i64,
    ) {
        let Some(entity) = self.members.get(&session).map(|member| member.entity) else {
            return;
        };
        match self.registry.use_experience_coin(session, item) {
            Ok(used) => {
                let id = u64::try_from(item).unwrap_or_default();
                let consumed = protocol::experience_coin_consumed(entity.0, used.container, id);
                self.deliver_frame(session, vec![consumed], Delivery::Reliable);
                self.route_with_progress(store, used.events);
                info!(session = %session, "an experience coin used");
            }
            Err(error) => {
                debug!(session = %session, %error, "an experience coin's use refused");
                self.count_refused(&error);
                self.cancel_interaction(session, entity, counter);
            }
        }
    }

    /// `account`'s TRV mastery as its next world entry finds it: as the store keeps it
    /// ([`MASTERY_KEY`]), made sound against the track, level 0 raised to 1 ([`Mastery::entered`],
    /// the official entry's floor). A store that holds none or cannot be read gives level 0
    /// raised so.
    pub(super) fn stored_mastery(&self, store: &mut Store, account: AccountId) -> Mastery {
        let stored: StoredMastery = self.stored_extra(store, account, MASTERY_KEY);
        let table = &self.registry.content().mastery;
        Mastery::new(stored.level, stored.xp, stored.total, table).entered(table)
    }

    /// `mastery` as 0x1C4 shows it, with the reward ids of its levels; `None` at level 0.
    pub(super) fn shown_mastery(&self, mastery: Mastery) -> Option<MasteryShown> {
        (mastery.level > 0).then(|| MasteryShown {
            level: mastery.level,
            xp: mastery.xp,
            total: mastery.total,
            rewards: self.registry.content().mastery.rewards_to(mastery.level),
        })
    }

    /// `change` of the TRV mastery of `account`'s player (module docs), audited as `action` by
    /// `actor`.
    pub(crate) fn change_mastery(
        &mut self,
        store: &mut Store,
        actor: Actor,
        action: &str,
        account: AccountId,
        change: ProgressChange,
    ) -> Result<MasteryMade, ProgressRefusal> {
        let session = self
            .session_of_account(account)
            .filter(|session| self.registry.world_of(*session).is_some());
        let before = match session.and_then(|session| self.members.get(&session)) {
            Some(member) => member.mastery,
            None => self.stored_mastery(store, account),
        };
        let table = &self.registry.content().mastery;
        let (after, gained) = before.changed(change, table);
        let (max_level, needed) = (table.max_level(), table.needed(after.level));
        let needed_before = table.needed(before.level);
        let power_rank = table.power_rank(after.level, &self.registry.content().power_ranks);
        self.store_extra(store, account, MASTERY_KEY, &StoredMastery::of(after))?;
        if let Some(session) = session {
            let told = MasteryGrant {
                points: gained,
                source: protocol::MASTERY_NO_SOURCE,
                detail: 0,
                name: String::new(),
            };
            let told = (gained > 0).then_some(told);
            self.mastery_told(session, before, after, told.as_slice());
        }
        if after.level > before.level {
            self.pay_mastery(store, account, after.level);
        }
        let note = format!(
            "mastery: level {} xp {} to level {} xp {}",
            before.level, before.xp, after.level, after.xp
        );
        audit_progress(store, actor, action, account, &note);
        Ok(MasteryMade {
            online: session.is_some(),
            before,
            after,
            gained,
            power_rank,
            max_level,
            needed_before,
            needed,
        })
    }

    /// The grants of TRV mastery the collectables `new` (each `KCollectionType` and key) pay
    /// their player in play (module docs): a style under the helmet's source when the look of gear
    /// holds it as of the Helmet appearance type (INFERRED); a badge pays nothing
    /// here.
    pub(super) fn collected_mastery(&self, new: &[(i64, String)]) -> Vec<MasteryGrant> {
        let content = self.registry.content();
        let slowdown = content.data.tuning().mastery.slowdown;
        let looks = self.entry.players().looks();
        let helmet = |key: &str| {
            let style = looks.style(key);
            style.is_some_and(|style| style.appearance.appearance_type == appearance_type::HELMET)
        };
        let paid = new
            .iter()
            .filter(|(kind, _)| *kind != collection_type::BADGE);
        let paid = paid.filter_map(|(kind, key)| {
            let helmet = *kind == collection_type::EQUIPMENT_APPEARANCE && helmet(key);
            let multipliers = &content.multipliers;
            (content.mastery).for_collectable(*kind, key, helmet, multipliers, slowdown)
        });
        paid.collect()
    }

    /// The grants of TRV mastery its active class's `levels` up to `progress` pay `profile`'s
    /// player in play (module docs): each level gained, the milestones among them, then each level
    /// skin of the class's that the levels reach and the player had not earned (INFERRED), as a
    /// costume of its multiplier.
    pub(super) fn class_mastery(
        &self,
        profile: &PlayerProfile,
        progress: Progress,
        levels: u32,
    ) -> Vec<MasteryGrant> {
        use collection_type::SKIN;
        let content = self.registry.content();
        let (table, slowdown) = (&content.mastery, content.data.tuning().mastery.slowdown);
        let grant = |source, detail: u32| table.grant(source, detail.into(), "", 1.0, slowdown);
        let from = progress.level.saturating_sub(levels);
        let gained = from + 1..=progress.level;
        let levels_paid = gained
            .clone()
            .filter_map(|level| grant(CLASS_LEVEL_SOURCE, level));
        let mut grants: Vec<MasteryGrant> = levels_paid.collect();
        for &(at, source) in &CLASS_MILESTONES {
            if gained.contains(&at) {
                grants.extend(grant(source, at));
            }
        }
        let (players, multipliers) = (self.entry.players(), &content.multipliers);
        let before = super::before_level_up(profile, progress, levels);
        let skin = |skin| table.for_collectable(SKIN, skin, false, multipliers, slowdown);
        for reached in players.level_skins(profile.active_class, from, progress.level) {
            if !players.earned(&before, SKIN, reached) {
                grants.extend(skin(reached));
            }
        }
        grants
    }

    /// The grants of TRV mastery the profession tiers `tiers` (each its profession) pay their
    /// player in play (module docs).
    pub(super) fn tier_mastery(&self, tiers: &[i64]) -> Vec<MasteryGrant> {
        let content = self.registry.content();
        let slowdown = content.data.tuning().mastery.slowdown;
        let tier = |&profession: &i64| {
            (content.mastery).grant(PROFESSION_TIER_SOURCE, profession, "", 1.0, slowdown)
        };
        tiers.iter().filter_map(tier).collect()
    }

    /// The TRV mastery `grants` that `session`'s player earned in play: their sum kept and each
    /// told as an admin's gain is ([`WorldHost::change_mastery`]), with no audit row; nothing for
    /// none.
    pub(super) fn earn_mastery(
        &mut self,
        store: &mut Store,
        session: SessionId,
        grants: &[MasteryGrant],
    ) {
        let Some((account, before)) = self.members.get(&session).map(|m| (m.account, m.mastery))
        else {
            return;
        };
        let points = grants
            .iter()
            .map(|grant| grant.points)
            .fold(0, u32::saturating_add);
        if points == 0 {
            return;
        }
        let table = &self.registry.content().mastery;
        let (after, _) = before.changed(ProgressChange::Gain(points), table);
        match self.store_extra(store, account, MASTERY_KEY, &StoredMastery::of(after)) {
            Ok(()) => self.mastery_told(session, before, after, grants),
            Err(error) => warn!(account = %account, %error, "earned mastery not stored"),
        }
        if after.level > before.level {
            self.pay_mastery(store, account, after.level);
        }
    }

    /// Pays `account` the rewards of the mastery levels above the highest paid
    /// ([`MASTERY_PAID_KEY`]) up to `level`, each claim paid whole, at a
    /// level gained and at join.
    pub(super) fn pay_mastery(&mut self, store: &mut Store, account: AccountId, level: u32) {
        let Some(catalog) = self.catalog.clone() else {
            return;
        };
        // A mark that does not read pays nothing.
        let paid: Option<u32> = self.read_extra(store, account, MASTERY_PAID_KEY);
        let (Some(prefix), Some(paid)) = (catalog.mastery_prefix(), paid.filter(|p| level > *p))
        else {
            return;
        };
        let content = self.registry.content();
        let ids = content.mastery.rewards_above(paid, level);
        let keys: Vec<String> = ids.iter().map(|id| format!("{prefix}{id}")).collect();
        let product = catalog.claimed(&content.claims, &keys, Claiming::NoItems);
        if product.id.is_empty() {
            return;
        }
        let paid = serde_json::Value::from(level);
        let marks = [(MASTERY_PAID_KEY, &paid)];
        match self.give_claim(store, account, &keys, Claiming::NoItems, &marks) {
            Ok(gave) => self.tell_gave(account, gave),
            Err(reason) => debug!(?reason, "no mastery reward paid"),
        }
    }

    /// `account`'s privilege level set to `privilege` by `actor` (`account.privilege`; ours, for
    /// tests that need staff): kept in the store ([`PRIVILEGE_KEY`]), audited and told at once with
    /// `SetEffectivePrivilegeLevel (int)` (FACT, docs/research/protocol-map/player-build.md section
    /// 1). Returns whether the player was in a world.
    ///
    /// # Errors
    ///
    /// [`ProgressRefusal::Store`] when the store fails; nothing changed then.
    pub(crate) fn change_privilege(
        &mut self,
        store: &mut Store,
        actor: Actor,
        account: AccountId,
        privilege: i64,
    ) -> Result<bool, ProgressRefusal> {
        let before: i64 = self.stored_extra(store, account, PRIVILEGE_KEY);
        self.store_extra(store, account, PRIVILEGE_KEY, &privilege)?;
        // The carry limits pass staff, as their client lets them (libretrv_world::item_limits).
        self.registry.set_privilege(account, privilege);
        let session = self
            .session_of_account(account)
            .filter(|session| self.registry.world_of(*session).is_some());
        if let Some(session) = session
            && let Some(member) = self.members.get_mut(&session)
        {
            member.privilege = privilege;
            let event = protocol::privilege_event(member.entity.0, privilege);
            self.deliver_frame(session, vec![event], Delivery::Reliable);
        }
        let note = format!("privilege {before} to {privilege}");
        audit_progress(store, actor, "account.privilege", account, &note);
        Ok(session.is_some())
    }

    /// `points` of TRV mastery gained from `before`: the mastery after, the points gained, and
    /// what the store keeps of it ([`MASTERY_KEY`]), for a claim's mark (`super::badges`).
    pub(super) fn mastery_gain(
        &self,
        before: Mastery,
        points: u32,
    ) -> (Mastery, u32, serde_json::Value) {
        let table = &self.registry.content().mastery;
        let (after, gained) = before.changed(ProgressChange::Gain(points), table);
        let stored = serde_json::to_value(StoredMastery::of(after)).unwrap_or_default();
        (after, gained, stored)
    }

    /// `session`'s player's mastery went from `before` to `after` by `told`, each grant told with
    /// its source: its member and stats keep it and the clients are told (module docs).
    pub(super) fn mastery_told(
        &mut self,
        session: SessionId,
        before: Mastery,
        after: Mastery,
        told: &[MasteryGrant],
    ) {
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        member.mastery = after;
        self.market_opened(session, (before.level, after.level));
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        if let Some(tally) = member.tally.as_mut() {
            tally.score(super::boards::Source::Mastery, after.total as f64);
        }
        let (account, entity) = (member.account, member.entity.0);
        let mut own = Vec::new();
        let mut seen = Vec::new();
        for grant in told {
            let what = (grant.detail, grant.name.as_str());
            let points = grant.points;
            own.push(protocol::mastery_experience(
                entity,
                points,
                grant.source,
                what,
            ));
        }
        if after.level > before.level {
            let effects = protocol::mastery_level_up(entity, after.level);
            own.push(effects.clone());
            seen.push(effects);
        }
        // Level 0 again: the client's defaults.
        let shown = self.shown_mastery(after).unwrap_or_default();
        if let Some((mine, theirs)) = self.entry.mastery(&shown) {
            own.push(class_switch_update(entity, vec![(MASTERY, mine)]));
            if after.level != before.level {
                seen.push(class_switch_update(entity, vec![(MASTERY, theirs)]));
            }
        }
        self.deliver_frame(session, own, Delivery::Reliable);
        if !seen.is_empty() {
            self.deliver_to_mates(session, &seen, Delivery::Reliable);
        }
        match self.registry.set_mastery(session, after.level) {
            Ok(events) => {
                self.route(events, None);
            }
            Err(error) => error!(%error, "the mastery's stats could not be set"),
        }
        if after.level != before.level {
            info!(account = %account, "a player's mastery level changed");
        }
    }
}

/// The audit row of an admin's change of a player's state (`xp.grant`, `mastery.set`,
/// `garden.age`, `crafting.skill` and the like), naming the account; a failed write is logged.
pub(super) fn audit_progress(
    store: &mut Store,
    actor: Actor,
    action: &str,
    account: AccountId,
    note: &str,
) {
    let target = format!("account:{}", account.0);
    if let Err(error) = audit(store, actor, action, &target, note) {
        error!(%error, action, "the audit row of a player's progress could not be written");
    }
}

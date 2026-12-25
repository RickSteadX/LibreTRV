//! An admin's change of a class's progress (`xp.grant`, `level.set`).

use libretrv_content::tables::{MasteryGrant, appearance_type, collection_type};
use libretrv_store::{AccountId, Actor, Store, StoreError};
use libretrv_world::progress::{MAX_LEVEL, Mastery, Progress, ProgressChange, Track};
use libretrv_world::{ClassId, SessionId, WorldError};
use serde::{Deserialize, Serialize};
use tracing::{debug, error, info, warn};

use super::{Delivery, WorldHost, class_switch_update};
use crate::admin::audit;
use crate::protocol;
use crate::world::content::{
    Claiming, GEODE_MASTERY, MASTERY, MasteryShown, PVP_MASTERY, PlayerProfile,
};

/// The key of `profile_meta`'s `extra` under which trvd keeps a player's class list's sort, an
/// integer (`SetClassSortOption`, [`WorldHost::set_class_sort`]).
pub(crate) const CLASS_SORT_KEY: &str = "class_sort";

/// The key of `profile_meta`'s `extra` under which trvd keeps a player's TRV mastery:
/// `{level, xp, total}` ([`Mastery`]).
pub(crate) const MASTERY_KEY: &str = "mastery";

/// The key of `profile_meta`'s `extra` under which trvd keeps the highest mastery level whose
/// rewards it paid ([`WorldHost::pay_mastery`]).
pub(crate) const MASTERY_PAID_KEY: &str = "mastery_paid";

/// The key of `profile_meta`'s `extra` under which trvd keeps a player's Geode mastery, as
/// [`MASTERY_KEY`] the TRV one.
pub(crate) const GEODE_MASTERY_KEY: &str = "geode_mastery";

/// The key of `profile_meta`'s `extra` under which trvd keeps the highest Geode mastery level
/// whose rewards it paid, as [`MASTERY_PAID_KEY`] the TRV one.
pub(crate) const GEODE_MASTERY_PAID_KEY: &str = "geode_mastery_paid";

/// The key of `profile_meta`'s `extra` under which trvd keeps a player's Battle Level, as
/// [`MASTERY_KEY`] the TRV mastery.
pub(crate) const BATTLE_MASTERY_KEY: &str = "battle_mastery";

/// The key of `profile_meta`'s `extra` under which trvd keeps the highest Battle Level whose
/// rewards it paid, as [`MASTERY_PAID_KEY`] the TRV one.
pub(crate) const BATTLE_MASTERY_PAID_KEY: &str = "battle_mastery_paid";

/// The store keys of `track`: its mastery's and its paid mark's.
fn track_keys(track: Track) -> (&'static str, &'static str) {
    match track {
        Track::Trv => (MASTERY_KEY, MASTERY_PAID_KEY),
        Track::Geode => (GEODE_MASTERY_KEY, GEODE_MASTERY_PAID_KEY),
        Track::Pvp => (BATTLE_MASTERY_KEY, BATTLE_MASTERY_PAID_KEY),
    }
}

/// The key under which `profile_meta`'s `extra` keeps an account's privilege level, which an
/// admin sets (`account.privilege`); absent or 0, a player's (the entry's 100, seen).
pub(crate) const PRIVILEGE_KEY: &str = "privilege";

/// The privilege level of staff (400 or more); what `account.privilege staff` gives.
pub(crate) const STAFF_PRIVILEGE: i64 = 400;

/// The privilege level from which the client sends the extended `/club` commands
/// (`FUN_140485b90`: above 999); what `account.privilege developer` gives.
pub(crate) const DEVELOPER_PRIVILEGE: i64 = 1000;

/// A player's privilege level, as the official entry gave it (100 in the hub and the
/// adventure worlds): what `account.privilege player` gives back.
pub(crate) const PLAYER_PRIVILEGE: i64 = 100;

/// The mastery source (`KMetaExperienceType`) of a class level gained: ClassLevel (the
/// client's name), detail the new level.
const CLASS_LEVEL_SOURCE: i64 = 8;

/// A class's milestones, each its level and source: ClassLevel20Milestone and ClassLevelMax
/// (the client's names), detail the level.
const CLASS_MILESTONES: [(u32, i64); 2] = [(20, 9), (MAX_LEVEL, 10)];

/// The mastery source of a profession tier passed: ProfessionTier (the client's name), detail
/// the profession.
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
    /// active class without one, audited as `action` by `actor`.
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

    /// Puts `account`, in no world, at `level` in its class, for the load test's fighters
    /// (`crate::world::bench`).
    pub(crate) fn preset_level(&mut self, store: &mut Store, account: AccountId, level: u32) {
        let class = self.registry.stored_class(store, account).ok();
        let Some((class, wire)) = class.and_then(|class| Some((class, self.classes.wire(class)?)))
        else {
            return;
        };
        let before = self.stored_progress(store, account).remove(&class);
        let (after, _) = (before.unwrap_or_default()).changed(ProgressChange::SetLevel(level));
        self.store_progress(store, account, wire, after);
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
    /// docs).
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
        if gain {
            self.pay_paragon(store, session, class, (before.paragon, after));
            self.broadcast_levels(session, class, (before.level, before.paragon), after);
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
    /// ([`libretrv_world::Registry::use_experience_coin`]). First `OnConsumed` on the coin's
    /// container. Then the slot it left and its experience as a kill's
    /// ([`WorldHost::route_with_progress`]: `GrantExperience`, a level up's frames and the
    /// mastery its levels pay). A refused use cancels the interaction.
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

    /// `session`'s player's class list's sort (`SetClassSortOption`): kept in the store
    /// ([`CLASS_SORT_KEY`]) and shown in its 0x14 f13 from its next entry. The client keeps it
    /// itself, and the official server answers nothing, so nothing is sent.
    pub(crate) fn set_class_sort(
        &mut self,
        store: &mut Store,
        session: SessionId,
        sort: i64,
    ) -> Result<(), StoreError> {
        let Some(member) = self.members.get_mut(&session) else {
            return Ok(());
        };
        member.class_sort = sort;
        let account = member.account;
        self.store_extra(store, account, CLASS_SORT_KEY, &sort)
    }

    /// Keeps the progress of `class` (wire number `wire`) that `session`'s player just switched to
    /// when it plays it as a trial: its first play's level 1, the level row a trial keeps.
    pub(super) fn keep_trial(&mut self, session: SessionId, class: ClassId, wire: i64) {
        if !self.registry.on_trial(session) {
            return;
        }
        let Some(account) = self.members.get(&session).map(|member| member.account) else {
            return;
        };
        let progress = self.registry.player_progress(session);
        let progress = progress.and_then(|progress| progress.get(&class).copied());
        self.progress_later(account, wire, progress.unwrap_or_default());
    }

    /// `account`'s TRV mastery as its next world entry finds it ([`WorldHost::stored_track`]).
    pub(super) fn stored_mastery(&self, store: &mut Store, account: AccountId) -> Mastery {
        self.stored_track(store, account, Track::Trv)
    }

    /// `account`'s `track` mastery as its next world entry finds it: as the store keeps it
    /// ([`track_keys`]), made sound against the track; a level 0 raised to 1
    /// ([`Mastery::entered`], the official entry's floor, both tracks').
    pub(super) fn stored_track(
        &self,
        store: &mut Store,
        account: AccountId,
        track: Track,
    ) -> Mastery {
        let stored: StoredMastery = self.stored_extra(store, account, track_keys(track).0);
        let table = track.table(self.registry.content());
        Mastery::new(stored.level, stored.xp, stored.total, table).entered(table)
    }

    /// `mastery` as 0x1C4 shows it, with the reward ids of its levels; `None` at level 0.
    pub(super) fn shown_mastery(&self, mastery: Mastery) -> Option<MasteryShown> {
        self.shown_track(Track::Trv, mastery)
    }

    /// `track`'s `mastery` as its component shows it, with the reward ids of its levels; `None` at
    /// level 0.
    pub(super) fn shown_track(&self, track: Track, mastery: Mastery) -> Option<MasteryShown> {
        let table = track.table(self.registry.content());
        (mastery.level > 0).then(|| MasteryShown {
            level: mastery.level,
            xp: mastery.xp,
            total: mastery.total,
            rewards: table.rewards_to(mastery.level),
        })
    }

    /// `change` of the `track` mastery of `account`'s player, audited as `action`
    /// by `actor`.
    pub(crate) fn change_mastery(
        &mut self,
        store: &mut Store,
        actor: Actor,
        (action, track): (&str, Track),
        account: AccountId,
        change: ProgressChange,
    ) -> Result<MasteryMade, ProgressRefusal> {
        let session = self
            .session_of_account(account)
            .filter(|session| self.registry.world_of(*session).is_some());
        let before = match session.and_then(|session| self.members.get(&session)) {
            Some(member) => member.track(track),
            None => self.stored_track(store, account, track),
        };
        let content = self.registry.content();
        let table = track.table(content);
        let (after, gained) = before.changed(change, table);
        let (max_level, needed) = (table.max_level(), table.needed(after.level));
        let needed_before = table.needed(before.level);
        let power_rank = table.power_rank(after.level, &content.power_ranks);
        self.store_extra(
            store,
            account,
            track_keys(track).0,
            &StoredMastery::of(after),
        )?;
        if let Some(session) = session {
            let told = MasteryGrant {
                points: gained,
                source: protocol::MASTERY_NO_SOURCE,
                detail: 0,
                name: String::new(),
            };
            let told = (gained > 0).then_some(told);
            self.mastery_told(session, track, (before, after), told.as_slice());
        }
        if after.level > before.level {
            self.pay_mastery(store, account, track, after.level);
        }
        let name = match track {
            Track::Trv => "mastery",
            Track::Geode => "geode mastery",
            Track::Pvp => "battle level",
        };
        let note = format!(
            "{name}: level {} xp {} to level {} xp {}",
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

    /// The grants of `track` mastery the collectables `new` (each `KCollectionType` and key) pay
    /// their player in play. A style pays under the helmet's source when the look of gear holds
    /// it as of the Helmet appearance type. A badge pays nothing here.
    pub(super) fn collected_mastery(
        &self,
        track: Track,
        new: &[(i64, String)],
    ) -> Vec<MasteryGrant> {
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
        let (table, multipliers) = (track.table(content), track.multipliers(content));
        let paid = paid.filter_map(|(kind, key)| {
            let helmet = *kind == collection_type::EQUIPMENT_APPEARANCE && helmet(key);
            table.for_collectable(*kind, key, helmet, multipliers, slowdown)
        });
        paid.collect()
    }

    /// The grants of TRV mastery its active class's `levels` up to `progress` pay `profile`'s
    /// player in play. Each level gained, the milestones among them. Then each level skin of
    /// the class's that the levels reach and the player had not earned, as a costume of its
    /// multiplier.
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

    /// What a class's `levels` up to `progress` tell of Geode mastery: a grant of
    /// 0 points a level, under the TRV track's source and detail, when the Geode track is read.
    pub(super) fn class_geode_told(&self, progress: Progress, levels: u32) -> Vec<MasteryGrant> {
        if self.registry.content().geode_mastery.is_empty() {
            return Vec::new();
        }
        let from = progress.level.saturating_sub(levels);
        let told = (from + 1..=progress.level).map(|level| MasteryGrant {
            points: 0,
            source: CLASS_LEVEL_SOURCE,
            detail: level.into(),
            name: String::new(),
        });
        told.collect()
    }

    /// The grants of TRV mastery the profession tiers `tiers` (each its profession) pay their
    /// player in play.
    pub(super) fn tier_mastery(&self, tiers: &[i64]) -> Vec<MasteryGrant> {
        let content = self.registry.content();
        let slowdown = content.data.tuning().mastery.slowdown;
        let tier = |&profession: &i64| {
            (content.mastery).grant(PROFESSION_TIER_SOURCE, profession, "", 1.0, slowdown)
        };
        tiers.iter().filter_map(tier).collect()
    }

    /// The TRV mastery `grants` that `session`'s player earned in play
    /// ([`WorldHost::earn_track`]).
    pub(super) fn earn_mastery(
        &mut self,
        store: &mut Store,
        session: SessionId,
        grants: &[MasteryGrant],
    ) {
        self.earn_track(store, session, Track::Trv, grants);
    }

    /// The `track` mastery `grants` that `session`'s player earned in play: their sum kept and
    /// each told as an admin's gain is ([`WorldHost::change_mastery`]), with no audit row; grants
    /// of 0 points in all are told alone, and none tell nothing.
    pub(super) fn earn_track(
        &mut self,
        store: &mut Store,
        session: SessionId,
        track: Track,
        grants: &[MasteryGrant],
    ) {
        let Some((account, before)) = self
            .members
            .get(&session)
            .map(|m| (m.account, m.track(track)))
        else {
            return;
        };
        let points = grants
            .iter()
            .map(|grant| grant.points)
            .fold(0, u32::saturating_add);
        if points == 0 {
            if !grants.is_empty() {
                self.tell_grants(session, track, grants);
            }
            return;
        }
        let table = track.table(self.registry.content());
        let (after, _) = before.changed(ProgressChange::Gain(points), table);
        let key = track_keys(track).0;
        match self.store_extra(store, account, key, &StoredMastery::of(after)) {
            Ok(()) => self.mastery_told(session, track, (before, after), grants),
            Err(error) => warn!(account = %account, %error, "earned mastery not stored"),
        }
        if after.level > before.level {
            self.pay_mastery(store, account, track, after.level);
        }
    }

    /// Pays `account` the rewards of the `track` mastery levels above the highest paid
    /// ([`track_keys`]) up to `level`, each claim paid whole. It pays at a level gained and at
    /// join. It pays the TRV track's cubits and credits alone, and the Geode track's and Battle
    /// Level's items too.
    pub(super) fn pay_mastery(
        &mut self,
        store: &mut Store,
        account: AccountId,
        track: Track,
        level: u32,
    ) {
        if track == Track::Trv {
            self.count_referral(store, account, level);
        }
        let Some(catalog) = self.catalog.clone() else {
            return;
        };
        let paid_key = track_keys(track).1;
        // A mark that doesn't read pays nothing.
        let paid: Option<u32> = self.read_extra(store, account, paid_key);
        let Some(paid) = paid.filter(|p| level > *p) else {
            return;
        };
        let content = self.registry.content();
        let table = track.table(content);
        let prefixed = |prefix: Option<&str>| {
            let ids = table.rewards_above(paid, level).into_iter();
            let keys = prefix.map(|prefix| ids.map(|id| format!("{prefix}{id}")).collect());
            keys.unwrap_or_default()
        };
        // Battle Level's rewards name their claims (their field 4); the other tracks' are named
        // after their ids.
        let keys: Vec<String> = match track {
            Track::Trv => prefixed(catalog.mastery_prefix()),
            Track::Geode => prefixed(catalog.geode_mastery_prefix()),
            Track::Pvp => table.claims_above(paid, level),
        };
        if keys.is_empty() {
            return;
        }
        let claiming = match track {
            Track::Trv => Claiming::NoItems,
            Track::Geode | Track::Pvp => Claiming::Items,
        };
        let product = catalog.claimed(&content.claims, &keys, claiming);
        if product.id.is_empty() {
            return;
        }
        let paid = serde_json::Value::from(level);
        let marks = [(paid_key, &paid)];
        match self.give_claim(store, account, &keys, claiming, &marks) {
            Ok(gave) => self.tell_gave(account, gave),
            Err(reason) => debug!(?reason, "no mastery reward paid"),
        }
    }

    /// `account`'s privilege level set to `privilege` by `actor` (`account.privilege`, for tests
    /// that need staff): kept in the store ([`PRIVILEGE_KEY`]), audited and told at once with
    /// `SetEffectivePrivilegeLevel (int)`.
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

    /// `session`'s player's `track` mastery went from `before` to `after` by `told`, each grant
    /// told with its source: its member and stats keep it and the clients are told.
    /// The TRV and Geode tracks score their boards; only the TRV track opens the Marketplace and
    /// moves the `mastery` steps.
    pub(super) fn mastery_told(
        &mut self,
        session: SessionId,
        track: Track,
        (before, after): (Mastery, Mastery),
        told: &[MasteryGrant],
    ) {
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        *member.track_mut(track) = after;
        if track == Track::Trv {
            self.market_opened(session, (before.level, after.level));
            // A mastery level may meet a title's `metalevel` (`titles`).
            if after.level > before.level {
                self.titles_due(session);
            }
        }
        let source = match track {
            Track::Trv => Some(super::boards::Source::Mastery),
            Track::Geode => Some(super::boards::Source::GeodeMastery),
            Track::Pvp => None,
        };
        if let Some(source) = source {
            self.score(session, source, after.total as f64);
        }
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let (account, entity) = (member.account, member.entity.0);
        let mut own = grants_told(entity, track, told);
        let mut seen = Vec::new();
        if after.level > before.level
            && let Some(effects) = protocol::track_level_up(entity, track, after.level)
        {
            own.push(effects.clone());
            seen.push(effects);
        }
        // Level 0 again: the client's defaults.
        let shown = self.shown_track(track, after).unwrap_or_default();
        let wire = match track {
            Track::Trv => MASTERY,
            Track::Geode => GEODE_MASTERY,
            Track::Pvp => PVP_MASTERY,
        };
        if let Some((mine, theirs)) = self.entry.mastery(wire, &shown) {
            own.push(class_switch_update(entity, vec![(wire, mine)]));
            if after.level != before.level {
                seen.push(class_switch_update(entity, vec![(wire, theirs)]));
            }
        }
        self.deliver_frame(session, own, Delivery::Reliable);
        if !seen.is_empty() {
            self.deliver_to_mates(session, &seen, Delivery::Reliable);
        }
        match self.registry.set_track(session, track, after.level) {
            Ok(events) => {
                self.route(events, None);
            }
            Err(error) => error!(%error, "the mastery's stats could not be set"),
        }
        if after.level != before.level {
            info!(account = %account, ?track, "a player's mastery level changed");
        }
        if track == Track::Trv && after.level > before.level {
            let level = i64::from(after.level);
            self.adventure_event(
                session,
                &libretrv_world::adventures::Event::Mastery { level },
            );
        }
    }

    /// `told`, grants of `track` that changed nothing, to `session`'s player's own client.
    fn tell_grants(&mut self, session: SessionId, track: Track, told: &[MasteryGrant]) {
        let Some(entity) = self.members.get(&session).map(|member| member.entity.0) else {
            return;
        };
        self.deliver_frame(
            session,
            grants_told(entity, track, told),
            Delivery::Reliable,
        );
    }
}

/// `GrantExperience` of each of `told` on `track`'s component, to the player's own entity `entity`.
fn grants_told(
    entity: u64,
    track: Track,
    told: &[MasteryGrant],
) -> Vec<libretrv_codec::RawMessage> {
    let told = told.iter().filter_map(|grant| {
        let what = (grant.detail, grant.name.as_str());
        protocol::track_experience(entity, track, grant.points, grant.source, what)
    });
    told.collect()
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

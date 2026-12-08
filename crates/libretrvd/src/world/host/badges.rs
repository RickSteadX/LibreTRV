//! Badges earned by play: the badges with a group and rank are owned only once earned, as rows
//! (`super::collections`), even under an admin's all-collections switch; the tips by all. Each
//! member's tally keeps per counter the least target of the tiers due next, so that an act reaching
//! one marks it due. After the think's routing, and at the first think after a join, a due member's
//! groups pay each tier whose goal is met, lowest rank first ([`WorldHost::pay_badges`]): one
//! [`WorldHost::give_claim`] of the tier's rewards, whose commit holds the `badges` mark (each
//! group's highest rank paid) and the tier's mastery, paid or waiting in the Claims window when the
//! bag is full, so that a tier pays once. Its frame is `GrantExperience`, `OnCompletedBadge`, the
//! goods, the claims, then 0x1C4. A goal is a counter's (a Shadow Tower boss's through its floor
//! set), the souls of a dragon, Paragon levels across classes, classes at a level and power rank
//! (the subclass badge), a class owned for its entitlement, friends made (the store's list),
//! referrals counted (`super::referrals`), or a tier of no counter met as
//! data/metrics.yaml's `badges` says. Those of no counter are checked at the join and when what
//! they read changes: a Paragon level, a level up or a subclass chosen, a class given (a store
//! purchase, a coin, a claim or an admin's grant), a soul or a recipe item consumed, a friend made. `badges.grant` pays a tier as a crossing would ([`WorldHost::grant_badge`]). The New
//! Year dragon's tier is met by earning the mount (data/metrics.yaml), whose child rule writes the
//! bronze badge's row beside it, outside the tier's mark (`super::collections`); the tier then pays
//! at the next check, and both writes hold once.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use libretrv_admin::results::BadgeHeld;
use libretrv_content::tables::{BadgeGroup, BadgeTier, Goal, PLAYER_METRICS, collection_type};
use libretrv_store::claims::UNCLAIMED;
use libretrv_store::{AccountId, Actor, Relation, Store, StoreError};
use libretrv_world::{SessionId, WorldContent};
use tracing::{debug, warn};

use super::progress::{MASTERY_KEY, audit_progress};
use super::tally::{NoneRule, SLOTS, SOULS_ROW, boss_slot, none_rule};
use super::{Delivery, WorldHost};
use crate::protocol;
use crate::world::content::{Claiming, class_of_entitlement};

/// The key of `profile_meta`'s `extra` under which trvd keeps each badge group's highest rank
/// paid: written only as the mark of its tier's claims.
pub(crate) const BADGES_KEY: &str = "badges";

/// Each group's highest rank paid ([`BADGES_KEY`]).
type Paid = BTreeMap<String, i64>;

/// The classes the subclass badge's tiers ask at their level and power rank: "Upgrade 15 classes
/// to Level {0} + Power Rank {1}" (FACT, its text; INFERRED that the status counts so many).
const SUBCLASS_BADGE_CLASSES: usize = 15;

/// `group`'s tier due next above `paid`: the first in file order of a higher rank.
fn next_tier<'g>(group: &'g BadgeGroup, paid: &Paid) -> Option<&'g BadgeTier> {
    let paid = paid.get(&group.id).copied().unwrap_or(-1);
    group.tiers.iter().find(|tier| tier.rank > paid)
}

/// The counter `goal` reads and its target, for a counter's or a Shadow Tower boss's.
fn counted(goal: &Goal) -> Option<(usize, i64)> {
    match goal {
        Goal::Metric { metric, target } => Some((usize::try_from(*metric).ok()?, *target)),
        Goal::BossKilled {
            boss,
            kills,
            difficulty,
        } => Some((boss_slot(boss, *difficulty)?, *kills)),
        _ => None,
    }
}

/// The recipes the recipe items of the gardening badge's tag (data/tuning.yaml's `badge_tag`)
/// teach, as the registry spells them; none, known by no player, when they teach none or one the
/// book lacks.
pub(super) fn badge_recipes(content: &WorldContent) -> Option<BTreeSet<String>> {
    let tag = &content.data.tuning().gardening.badge_tag;
    let items = content.items.items.iter();
    let tagged = items.filter(|def| def.tags.contains(tag));
    let taught = tagged.flat_map(|def| &def.teaches);
    let ids = taught.map(|key| content.recipes.get(key).map(|recipe| recipe.id.clone()));
    ids.collect::<Option<BTreeSet<_>>>()
        .filter(|ids| !ids.is_empty())
}

impl WorldHost {
    /// Pays the badge tiers each due member met (module docs).
    pub(super) fn pay_badges(&mut self, store: &mut Store) {
        let due = self
            .members
            .iter()
            .filter(|(_, m)| m.tally.as_ref().is_some_and(|t| t.due));
        let due: Vec<SessionId> = due.map(|(session, _)| *session).collect();
        for session in due {
            // Titles first: the badges' check sets the goals of the titles still unowned.
            self.earn_titles(store, session);
            self.check_badges(store, session, None);
        }
    }

    /// Pays `session`'s player each tier met, group by group, `consumed` the item it consumed
    /// now, then sets its goals; each group's highest rank paid, none when that did not read.
    pub(super) fn check_badges(
        &mut self,
        store: &mut Store,
        session: SessionId,
        consumed: Option<&str>,
    ) -> Option<Paid> {
        let member = self.members.get_mut(&session)?;
        let account = member.account;
        member
            .tally
            .as_mut()
            .into_iter()
            .for_each(|t| t.due = false);
        // A mark that does not read pays nothing; any goal is met, so the next act checks again.
        let Some(mut paid) = self.read_extra::<Paid>(store, account, BADGES_KEY) else {
            warn!("a player's badges paid did not read; none pays");
            let tally = self
                .members
                .get_mut(&session)
                .and_then(|m| m.tally.as_mut());
            tally.into_iter().for_each(|tally| tally.goals = [0; SLOTS]);
            return None;
        };
        let content = Arc::clone(self.registry.content());
        for group in &content.badges.groups {
            let met = |host: &Self, store: &mut Store, tier: &BadgeTier| {
                host.met(store, session, (&group.id, tier), consumed)
            };
            while let Some(tier) = next_tier(group, &paid).filter(|t| met(self, store, t)) {
                let to = (account, Some(session));
                if !self.pay_tier(store, to, &group.id, tier, &mut paid) {
                    break;
                }
            }
        }
        let mut goals = [i64::MAX; SLOTS];
        for tier in content
            .badges
            .groups
            .iter()
            .filter_map(|g| next_tier(g, &paid))
        {
            if let Some((m, target)) = counted(&tier.goal)
                && let Some(goal) = goals.get_mut(m)
            {
                *goal = (*goal).min(target);
            }
        }
        self.title_goals(session, &mut goals);
        let tally = self
            .members
            .get_mut(&session)
            .and_then(|m| m.tally.as_mut());
        tally.into_iter().for_each(|tally| tally.goals = goals);
        Some(paid)
    }

    /// Marks `session`'s player's badges due, after a change of what the subclass badge counts
    /// (a subclass chosen, a level up): its tier is met by no counter.
    pub(super) fn subclass_badges_due(&mut self, session: SessionId) {
        self.badges_due(session);
    }

    /// Marks `session`'s player's badges due, after a class it was given: an entitlement's tier
    /// (the Vanguardian's `hero_unlocked_badge`) is met by no counter, so it pays at the next think
    /// and not at the next join.
    pub(super) fn class_badges_due(&mut self, session: SessionId) {
        self.badges_due(session);
    }

    /// Marks `account`'s player's badges due when it is in this world, after a friend made
    /// (`crate::friends`): the Friends Added badge is met by no counter.
    pub(crate) fn friends_badges_due(&mut self, account: AccountId) {
        if let Some(session) = self.session_of_account(account) {
            self.badges_due(session);
        }
    }

    pub(super) fn badges_due(&mut self, session: SessionId) {
        let tally = self
            .members
            .get_mut(&session)
            .and_then(|m| m.tally.as_mut());
        tally.into_iter().for_each(|tally| tally.due = true);
    }

    /// Whether `session`'s player met `group`'s `tier` (module docs), `consumed` the item it
    /// consumed now.
    fn met(
        &self,
        store: &mut Store,
        session: SessionId,
        (group, tier): (&str, &BadgeTier),
        consumed: Option<&str>,
    ) -> bool {
        let Some(member) = self.members.get(&session) else {
            return false;
        };
        let Some(tally) = member.tally.as_ref() else {
            return false;
        };
        match &tier.goal {
            Goal::DragonSouls { dragon, souls } => tally.souls_of(*dragon) >= *souls,
            Goal::ParagonAcross { level, classes } => {
                let progress = self.registry.player_progress(session).unwrap_or_default();
                let at = progress.values().filter(|p| i64::from(p.paragon) >= *level);
                i64::try_from(at.count()).unwrap_or(i64::MAX) >= *classes
            }
            Goal::SubclassEquipped { level, power_rank } => {
                let asked = (*level, *power_rank);
                let at = self.registry.classes_at(store, session, asked);
                at.is_ok_and(|at| at >= SUBCLASS_BADGE_CLASSES)
            }
            Goal::Friends { count } => {
                let friends = store.friends().count(member.account, Relation::Friend);
                friends.is_ok_and(|friends| i64::try_from(friends).unwrap_or(i64::MAX) >= *count)
            }
            Goal::Referrals { count } => {
                let counted = store.auth().referrals_counted(member.account);
                counted.is_ok_and(|counted| i64::from(counted) >= *count)
            }
            Goal::Entitlement { name } => {
                let owned = store.profile().owned_classes(member.account);
                let owned = owned.unwrap_or_default();
                class_of_entitlement(name).is_some_and(|class| owned.iter().any(|o| o == class))
            }
            Goal::None => match none_rule(group) {
                Some(NoneRule::Owns(key)) => {
                    let players = self.entry.players();
                    let kind = players.kind_of(key);
                    // Earned, not the switch's: the switch writes nothing (`collections`).
                    kind.is_some_and(|kind| players.earned_of(&member.collected, kind, key))
                }
                Some(NoneRule::KnowsBadgeRecipes) => (self.badge_recipes.as_ref())
                    .is_some_and(|recipes| recipes.is_subset(&member.recipes)),
                Some(NoneRule::Consumes(item)) => consumed == Some(item.as_str()),
                None => false,
            },
            goal => counted(goal)
                .is_some_and(|(m, target)| tally.values().get(m).is_some_and(|v| *v >= target)),
        }
    }

    /// The badge group whose tier due next for `session`'s player is met by consuming `item`, and
    /// that tier's rank.
    pub(super) fn consumed_for(
        &mut self,
        store: &mut Store,
        session: SessionId,
        item: &str,
    ) -> Option<(String, i64)> {
        let consumes = |group: &BadgeGroup| matches!(none_rule(&group.id), Some(NoneRule::Consumes(i)) if i == item);
        let content = Arc::clone(self.registry.content());
        let group = content.badges.groups.iter().find(|g| consumes(g))?;
        let account = self.members.get(&session)?.account;
        let paid: Paid = self.read_extra(store, account, BADGES_KEY)?;
        let next = next_tier(group, &paid).filter(|t| t.goal == Goal::None);
        next.map(|tier| (group.id.clone(), tier.rank))
    }

    /// An admin's `badges.grant` of `account`'s tier of `group` at `rank`:
    /// paid and marked as a crossing pays it, under one audit row, or refused.
    ///
    /// # Errors
    ///
    /// Why it was refused.
    pub(crate) fn grant_badge(
        &mut self,
        store: &mut Store,
        actor: Actor,
        account: AccountId,
        (group, rank): (&str, i64),
    ) -> Result<(), String> {
        let content = Arc::clone(self.registry.content());
        let group = content.badges.group(group);
        let Some(group) = group.filter(|g| g.tiers.iter().any(|t| t.rank == rank)) else {
            return Err(format!("no badge tier of rank {rank} in that group"));
        };
        let mut paid: Paid = self
            .read_extra(store, account, BADGES_KEY)
            .ok_or("the account's badges paid did not read")?;
        let tier = match next_tier(group, &paid) {
            Some(tier) if tier.rank == rank => tier,
            Some(tier) => return Err(format!("{}'s next tier is rank {}", group.id, tier.rank)),
            None => return Err(format!("{} is paid to its last tier", group.id)),
        };
        let to = (account, self.session_of_account(account));
        if !self.pay_tier(store, to, &group.id, tier, &mut paid) {
            return Err("the tier was not paid; the log says why".into());
        }
        let note = format!("{} rank {rank}", group.id);
        audit_progress(store, actor, "badges.grant", account, &note);
        Ok(())
    }

    /// Pays `account` `group`'s `tier` (module docs), marked in `paid`, its player told when it
    /// plays as `session`; whether it committed, paid or waiting.
    fn pay_tier(
        &mut self,
        store: &mut Store,
        (account, session): (AccountId, Option<SessionId>),
        group: &str,
        tier: &BadgeTier,
        paid: &mut Paid,
    ) -> bool {
        let content = Arc::clone(self.registry.content());
        let table = &content.badges;
        let member = session.and_then(|session| self.members.get(&session));
        let (entity, before) = match member {
            Some(member) => (member.entity.0, member.mastery),
            None => (0, self.stored_mastery(store, account)),
        };
        let keys = tier.rewards.iter().filter_map(|id| table.claim_key(id));
        let keys: Vec<String> = keys.map(str::to_owned).collect();
        // A tier whose own badge, its first reward, has no template pays nothing.
        let own = tier.rewards.first().and_then(|id| table.claim_key(id));
        if own.is_none_or(|key| content.claims.get(key).is_none()) {
            debug!(
                group,
                rank = tier.rank,
                "a badge tier without its own claim not paid"
            );
            return false;
        }
        // A tier with no badge prefab gives no mastery; one with its prefab what the files give.
        let slowdown = content.data.tuning().mastery.slowdown;
        let grant = table.prefab(group, tier.rank).and_then(|prefab| {
            let by = &content.multipliers;
            (content.mastery).for_collectable(collection_type::BADGE, prefab, false, by, slowdown)
        });
        let points = grant.as_ref().map_or(0, |grant| grant.points);
        let (after, gained, mastery) = self.mastery_gain(before, points);
        let mut marked = paid.clone();
        marked.insert(group.to_owned(), tier.rank);
        let badges = serde_json::to_value(&marked).unwrap_or_default();
        let mut marks = vec![(BADGES_KEY, &badges)];
        let mut told = vec![protocol::completed_badge(entity, group, tier.rank)];
        if let Some(grant) = grant.filter(|_| gained > 0) {
            marks.push((MASTERY_KEY, &mastery));
            let how = (grant.detail, grant.name.as_str());
            let paid = protocol::mastery_experience(entity, gained, grant.source, how);
            told.insert(0, paid);
        }
        // One frame: the events, then what the claims give and list, then the mastery.
        self.end_pass();
        self.pass = Some(BTreeMap::new());
        let events = told.len();
        if let Some(session) = session {
            self.deliver_frame(session, told, Delivery::Reliable);
        }
        let given = match self.give_claim(store, account, &keys, Claiming::Items, &marks) {
            Ok(gave) => {
                self.tell_gave(account, gave);
                if let Some(session) = session.filter(|_| gained > 0) {
                    let track = libretrv_world::progress::Track::Trv;
                    self.mastery_told(session, track, (before, after), &[]);
                }
                *paid = marked;
                true
            }
            Err(error) => {
                warn!(
                    ?error,
                    group, "a badge tier not paid; it is due at the next act"
                );
                let pass = self.pass.as_mut();
                let held = pass.zip(session).and_then(|(pass, s)| pass.get_mut(&s));
                held.into_iter()
                    .for_each(|held| _ = held.world.drain(..events));
                false
            }
        };
        self.end_pass();
        if given && after.level > before.level {
            let track = libretrv_world::progress::Track::Trv;
            self.pay_mastery(store, account, track, after.level);
        }
        given
    }

    /// `account`'s badges for `badges.list`, its counters as the store keeps them: per group, the
    /// highest rank paid, whether a paid tier waits in the Claims window, and the tier due next.
    ///
    /// # Errors
    ///
    /// [`StoreError`] when the store fails.
    pub(crate) fn badges_of(
        &mut self,
        store: &mut Store,
        account: AccountId,
    ) -> Result<Vec<BadgeHeld>, StoreError> {
        self.write_tallies(store, Some(account));
        let values: BTreeMap<i64, i64> = store.metrics().load(account)?.into_iter().collect();
        let claims = store.claims().list(account)?.into_iter();
        let waiting: BTreeSet<String> = (claims.filter(|row| row.state == UNCLAIMED))
            .filter_map(|row| row.template)
            .collect();
        let paid: Paid = self.stored_extra(store, account, BADGES_KEY);
        let referrals = store.auth().referrals_counted(account)?;
        let content = Arc::clone(self.registry.content());
        let table = &content.badges;
        let held = table.groups.iter().map(|group| {
            let rank = paid.get(&group.id).copied();
            let tiers = group
                .tiers
                .iter()
                .filter(|t| rank.is_some_and(|r| t.rank <= r));
            let mut own = tiers.filter_map(|t| table.claim_key(t.rewards.first()?));
            let next = next_tier(group, &paid).map(|tier| {
                let value = |row: i64| values.get(&row).copied().unwrap_or_default();
                let rank = tier.rank;
                match (&tier.goal, counted(&tier.goal)) {
                    (_, Some((m, target))) => {
                        let name = PLAYER_METRICS.get(m).copied().unwrap_or_default();
                        let held = value(i64::try_from(m).unwrap_or_default());
                        format!("rank {rank}: {name} {held} of {target}")
                    }
                    (Goal::DragonSouls { dragon, souls }, _) => {
                        let held = value(SOULS_ROW + dragon);
                        format!("rank {rank}: dragon {dragon}'s souls {held} of {souls}")
                    }
                    (Goal::Referrals { count }, _) => {
                        format!("rank {rank}: referrals {referrals} of {count}")
                    }
                    (Goal::None, _) if none_rule(&group.id).is_none() => {
                        format!("rank {rank}: {} is not served", tier.class)
                    }
                    (Goal::NotServed, _) => format!("rank {rank}: {} is not served", tier.class),
                    _ => format!("rank {rank}: {}, checked at the join", tier.class),
                }
            });
            BadgeHeld {
                group: group.id.clone(),
                paid: rank,
                waiting: own.any(|key| waiting.contains(key)),
                next,
            }
        });
        Ok(held.collect())
    }
}

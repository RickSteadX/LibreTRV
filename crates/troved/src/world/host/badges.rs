//! Badges earned by play (badges and leaderboards design sections 3.2 to 3.4), where
//! `world.badges` is `earned` ([`WorldHost::set_badges_earned`]): the badges with a group and rank
//! are owned only once earned (`super::collections`), the tips by all. Each member's tally keeps
//! per counter the least target of the tiers due next, so that an act reaching one marks it due.
//! After the think's routing, and at the first think after a join, a due member's groups pay each
//! tier whose goal is met, lowest rank first ([`WorldHost::pay_badges`]): one
//! [`WorldHost::give_claim`] of the tier's rewards, whose commit holds the `badges` mark (each
//! group's highest rank paid) and the tier's mastery, paid or waiting in the Claims window when
//! the bag is full, so that a tier pays once. Its frame is `GrantExperience`, `OnCompletedBadge`,
//! the goods, the claims, then 0x1C4. A goal is a counter's (a Shadow Tower boss's through its
//! floor set), the souls of a dragon, Paragon levels across classes, a class owned for its
//! entitlement, or a tier of no counter met as data/metrics.yaml's `badges` says (section 3.3).
//! Those of no counter are checked at the join and when what they read changes: a Paragon level,
//! a soul or a recipe item consumed. `badges.grant` pays a tier as a crossing would
//! ([`WorldHost::grant_badge`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use tracing::{debug, warn};
use trove_admin::results::BadgeHeld;
use trove_content::tables::{BadgeGroup, BadgeTier, Goal, PLAYER_METRICS, collection_type};
use trove_store::claims::UNCLAIMED;
use trove_store::{AccountId, Actor, Store, StoreError};
use trove_world::{SessionId, WorldContent};

use super::progress::{MASTERY_KEY, audit_progress};
use super::tally::{NoneRule, SLOTS, SOULS_ROW, boss_slot, none_rule};
use super::{Delivery, WorldHost};
use crate::protocol;
use crate::world::content::{Claiming, class_of_entitlement};

/// The key of `profile_meta`'s `extra` under which troved keeps each badge group's highest rank
/// paid: written only as the mark of its tier's claims.
pub(crate) const BADGES_KEY: &str = "badges";
/// A badge tier's Trove mastery before its multiplier (OBSERVED: `days_silver` gave 20).
const MASTERY_BASE: f32 = 20.0;
/// A badge's mastery source (OBSERVED, `days_silver`'s `GrantExperience`).
const MASTERY_SOURCE: i64 = 20;

/// Each group's highest rank paid ([`BADGES_KEY`]).
type Paid = BTreeMap<String, i64>;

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
fn badge_recipes(content: &WorldContent) -> Option<BTreeSet<String>> {
    let tag = &content.data.tuning().gardening.badge_tag;
    let items = content.items.items.iter();
    let tagged = items.filter(|def| def.tags.contains(tag));
    let taught = tagged.flat_map(|def| &def.teaches);
    let ids = taught.map(|key| content.recipes.get(key).map(|recipe| recipe.id.clone()));
    ids.collect::<Option<BTreeSet<_>>>()
        .filter(|ids| !ids.is_empty())
}

impl WorldHost {
    /// Whether badges are earned by play (`world.badges`), else owned by every account.
    pub(crate) fn set_badges_earned(&mut self, on: bool) {
        let items = &self.registry.content().items;
        let players = self.entry.players();
        let badges = players.collectables_of(collection_type::BADGE).into_iter();
        let earnable = badges.filter(|key| items.get(key).is_some_and(|item| item.badge.is_some()));
        let earnable: BTreeSet<String> = earnable.map(str::to_owned).collect();
        self.badges = on.then(|| Arc::new(earnable));
        self.badge_recipes = on.then(|| badge_recipes(self.registry.content())).flatten();
    }

    /// Whether badges are earned by play.
    pub(crate) fn badges_earned(&self) -> bool {
        self.badges.is_some()
    }

    /// Pays the badge tiers each due member met (module docs).
    pub(super) fn pay_badges(&mut self, store: &mut Store) {
        if self.badges.is_none() {
            return;
        }
        let due = self
            .members
            .iter()
            .filter(|(_, m)| m.tally.as_ref().is_some_and(|t| t.due));
        let due: Vec<SessionId> = due.map(|(session, _)| *session).collect();
        for session in due {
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
        let tally = self
            .members
            .get_mut(&session)
            .and_then(|m| m.tally.as_mut());
        tally.into_iter().for_each(|tally| tally.goals = goals);
        Some(paid)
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
            Goal::Entitlement { name } => {
                let owned = store.profile().owned_classes(member.account);
                let owned = owned.unwrap_or_default();
                class_of_entitlement(name).is_some_and(|class| owned.iter().any(|o| o == class))
            }
            Goal::None => match none_rule(group) {
                Some(NoneRule::Owns(key)) => {
                    let owns = self.entry.players().kind_of(key).is_some();
                    owns && !member.unowned.contains(key)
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
        next.filter(|_| self.badges.is_some())
            .map(|tier| (group.id.clone(), tier.rank))
    }

    /// An admin's `badges.grant` of `account`'s tier of `group` at `rank` (design section 2.7):
    /// paid and marked as a crossing pays it, under one audit row. Refused when badges are owned,
    /// for no such tier, or one that is not the group's next (a tier above an unpaid one waits,
    /// section 3.4).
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
        if self.badges.is_none() {
            return Err("badges are owned (world.badges)".into());
        }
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
        // A tier whose own badge, its first reward, has no template pays nothing (design section
        // 3.1).
        let own = tier.rewards.first().and_then(|id| table.claim_key(id));
        if own.is_none_or(|key| content.claims.get(key).is_none()) {
            debug!(
                group,
                rank = tier.rank,
                "a badge tier without its own claim not paid"
            );
            return false;
        }
        // A tier with no badge prefab gives no mastery.
        let prefab = table.prefab(group, tier.rank);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0 to 100
        let points = prefab.map_or(0, |prefab| {
            (MASTERY_BASE * table.multiplier(prefab)).round().max(0.0) as u32
        });
        let (after, gained, mastery) = self.mastery_gain(before, points);
        let mut marked = paid.clone();
        marked.insert(group.to_owned(), tier.rank);
        let badges = serde_json::to_value(&marked).unwrap_or_default();
        let mut marks = vec![(BADGES_KEY, &badges)];
        let mut told = vec![protocol::completed_badge(entity, group, tier.rank)];
        if let Some(prefab) = prefab.filter(|_| gained > 0) {
            marks.push((MASTERY_KEY, &mastery));
            let how = (collection_type::BADGE, prefab);
            told.insert(
                0,
                protocol::mastery_experience(entity, gained, MASTERY_SOURCE, how),
            );
        }
        // One frame: the events, then what the claims give and list, then the mastery (design
        // section 2.6).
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
                    self.mastery_told(session, before, after, 0);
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
            self.pay_mastery(store, account, after.level);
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

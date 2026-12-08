//! The contests: data/leaderboards.yaml's on boards trvd tracks, listed at each world entry in
//! the `leaderboardcontest` service's 0x2E6 and paid while `leaderboards.contests` is on. A period
//! pays `grace_s` after it ends, if it ends after `contests_since` (the first start with contests
//! on, kept in the store) and within `keep_weeks`: each player on its world thread, one a think,
//! after its join or the grace, a ranking read once a host and the marks once a join. Its tiers
//! earned by the REWARDS panel's rule (FACT `FUN_14034a350`: the score at least the tier's, the
//! tier's rank below 1 or the shown rank within it) go in one `give_claim`, each claim's text the
//! board, rank and score, the period marked paid ([`PAID_KEY`]) in that commit; none earned, the
//! mark alone.
//!
//! A board that ranks what stands now, whatever the period asked (Club Power Rank, and a board that
//! never resets in a weekly contest), pays from its standing kept in the store at the period's end
//! ([`WorldHost::keep_standing`]): the first host to pay the latest ended period keeps it, as it
//! ranks it then, and the host that prunes the boards keeps it once the grace passes if none did.
//! It holds each account that earned a tier; on a board of clubs, each member above Initiate whose
//! primary club placed (the row the REWARDS panel shows, FACT `FUN_140349be0`) and that joined it
//! before the end, with the club's rank and score. An older period never kept pays no one.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, PoisonError};
use std::time::Instant;

use libretrv_content::tables::{Claims, LeaderboardTable};
use libretrv_store::{AccountId, ClubId, Store, StoreError};
use libretrv_world::SessionId;
use libretrv_world::crafting::next_reset;
use serde::Deserialize;
use tracing::{info, warn};

use super::WorldHost;
use super::boards::{Boards, data};
use super::claims::Reward;
use crate::protocol::{self, BoardRow, ContestTier};
use crate::world::content::Claiming;

/// The profile `extra` key of the last period end paid, by contest board (a board is named in the
/// contests of its own period alone, [`Contests::load`]).
const PAID_KEY: &str = "contests_paid";
/// A contest claim's text: "Leaderboard Contest: {0}\nRank: {1} - Score: {2}" (FACT, ui.binfab;
/// INFERRED its use), the score shown whole.
const CONTEST_TEXT: &str = "$Claims_ContestDescription";
const WEEK_MS: i64 = 7 * 86_400_000;

/// A contest of data/leaderboards.yaml: its boards, `pick` of them a period in turn when named,
/// and its tiers.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Contest {
    boards: Vec<i64>,
    #[serde(default)]
    pick: Option<usize>,
    tiers: Vec<ContestTier>,
}

/// data/leaderboards.yaml's contests, by period.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ContestsFile {
    daily: Vec<Contest>,
    weekly: Vec<Contest>,
}

/// The contests trvd lists and pays (module docs), each with its `KLeaderboardResetType`.
#[derive(Debug, Default)]
pub(crate) struct Contests {
    contests: Vec<(i64, Contest)>,
}

impl Contests {
    /// data/leaderboards.yaml's contests on the boards of `table` trvd tracks for their period,
    /// each with the tiers whose claim `claims` has and whose items `refusal` gives no reason
    /// against; what is left out is logged.
    pub(crate) fn load(
        table: &LeaderboardTable,
        claims: &Claims,
        refusal: impl Fn(&str) -> Option<&'static str>,
    ) -> Self {
        let file = &data().contests;
        let rows = [(1, &file.daily), (2, &file.weekly)].into_iter();
        let rows: Vec<(i64, &Contest)> = rows
            .flat_map(|(reset, contests)| contests.iter().map(move |c| (reset, c)))
            .collect();
        let named = rows.iter().flat_map(|(_, c)| c.boards.iter().copied());
        let tracked = Boards::new(table, &named.collect());
        let mut contests = Vec::new();
        for (reset, contest) in rows {
            let mut contest = contest.clone();
            contest.boards.retain(|&board| {
                // An all-time board in a weekly contest: its standing at the week's end (OBSERVED,
                // the goldens' weekly mastery boards 1, 20 and 100), kept (module docs).
                // Club Power Rank, summed live, likewise (ours).
                let of = tracked.reset(board);
                let live = tracked.ranks_clubs(board) && reset == 2;
                let kept = of == Some(reset) || (of == Some(0) && reset == 2) || live;
                if !kept {
                    warn!(
                        board,
                        "a contest's board trvd does not track for its period, left out"
                    );
                }
                kept
            });
            contest.tiers.retain(|(key, ..)| {
                let why = match claims.get(key) {
                    None => Some("no claim template"),
                    Some(claim) => claim.items.iter().find_map(|(item, _)| refusal(item)),
                };
                if let Some(why) = why {
                    warn!(%key, "a contest tier of {why}, left out");
                }
                why.is_none()
            });
            if !contest.boards.is_empty() && !contest.tiers.is_empty() {
                contests.push((reset, contest));
            }
        }
        Self { contests }
    }

    /// The boards the contests name.
    pub(crate) fn boards(&self) -> BTreeSet<i64> {
        let boards = self.contests.iter().flat_map(|(_, c)| c.boards.iter());
        boards.copied().collect()
    }

    /// The contests of the period of `reset` that ends at `ends`: each board named then, with
    /// its tiers.
    fn named(&self, reset: i64, ends: i64) -> Vec<(i64, &[ContestTier])> {
        let length = next_reset(reset, ends).map_or(1, |next| next - ends);
        let turn = usize::try_from(ends / length).unwrap_or_default();
        let ours = self.contests.iter().filter(|(r, _)| *r == reset);
        ours.flat_map(|(_, contest)| {
            let len = contest.boards.len();
            let pick = contest.pick.unwrap_or(len).min(len);
            let board = move |i| contest.boards[(turn * pick + i) % len];
            (0..pick).map(move |i| (board(i), contest.tiers.as_slice()))
        })
        .collect()
    }
}

/// The keys of `tiers` that `rank` and `score` earn, by the REWARDS panel's rule (module docs).
fn earned(tiers: &[ContestTier], rank: i64, score: f64) -> impl Iterator<Item = &String> {
    let earns = move |(_, least, worst, _): &&ContestTier| {
        score >= *least && (*worst < 1 || rank <= *worst)
    };
    tiers.iter().filter(earns).map(|(key, ..)| key)
}

/// The ends of the periods of `reset` after `after` until `until`, oldest first.
fn ends_between(reset: i64, after: i64, until: i64) -> Vec<i64> {
    let ends = std::iter::successors(next_reset(reset, after), |&end| next_reset(reset, end));
    ends.take_while(|&end| end <= until).collect()
}

impl WorldHost {
    /// Lists and pays `contests`, none while they are off (module docs): the boards they name
    /// tracked, the start line kept or removed. Before any join: a member keeps the boards of its
    /// join.
    pub(crate) fn set_contests(&mut self, store: &mut Store, contests: Option<Arc<Contests>>) {
        let named = contests.as_ref().map(|c| c.boards()).unwrap_or_default();
        let boards = Boards::new(&self.registry.content().leaderboards, &named);
        self.boards = Arc::new(boards);
        let wall = self.registry.wall_ms(Instant::now());
        let since = store
            .metrics()
            .contests_since(contests.as_ref().map(|_| wall));
        let since = since.inspect_err(|error| warn!(%error, "contests' start did not read"));
        self.contests = contests.zip(since.ok().flatten());
    }

    /// Makes this host the one that removes the scores of old periods, now and at each crossing:
    /// the store thread's, which owns no world.
    pub(crate) fn prune_board_scores(&mut self, store: &mut Store) {
        self.prunes_boards = true;
        self.prune_boards(store, self.registry.wall_ms(Instant::now()));
    }

    /// Removes the scores of the periods that ended `keep_weeks` before `wall`, on the host that
    /// prunes them ([`WorldHost::prune_board_scores`]).
    pub(super) fn prune_boards(&self, store: &mut Store, wall: i64) {
        if !self.prunes_boards {
            return;
        }
        let before = wall - data().keep_weeks * WEEK_MS;
        if let Err(error) = store.metrics().prune(before) {
            warn!(%error, "old leaderboard scores were not removed");
        }
    }

    /// The `leaderboardcontest` service's 0x2E6 at `now`: the contests of the day and the week
    /// under way, none while they are off, and their ends; `None`, logged, when it is not built.
    pub(crate) fn contests_body(&self, now: Instant) -> Option<Vec<u8>> {
        let wall = self.registry.wall_ms(now);
        let ends = [0, 1, 2].map(|reset| next_reset(reset, wall).unwrap_or_default());
        let listed = |reset: usize| match &self.contests {
            Some((contests, _)) => contests.named(reset as i64, ends[reset]),
            None => Vec::new(),
        };
        let body = protocol::contests_body([0, 1, 2].map(listed), ends);
        body.inspect_err(|error| warn!(%error, "the contests could not be listed"))
            .ok()
    }

    /// Pays the contests of one member due a think: one that joined, or each once a period's
    /// grace passed (module docs).
    pub(super) fn pay_contests(&mut self, store: &mut Store, now: Instant) {
        let Some((contests, since)) = self.contests.clone() else {
            return;
        };
        let wall = self.registry.wall_ms(now);
        if self.contests_at.is_some_and(|at| wall >= at) {
            self.contests_at = None;
            let tallies = self.members.values_mut().filter_map(|m| m.tally.as_mut());
            tallies.for_each(|tally| tally.contests = true);
            if self.prunes_boards {
                self.keep_standings(store, &contests, (since, wall));
            }
        }
        let due = self.members.iter_mut().find_map(|(&session, member)| {
            let tally = member.tally.as_mut()?;
            std::mem::take(&mut tally.contests).then_some(session)
        });
        if let Some(session) = due {
            self.pay_contest(store, session, &contests, (since, wall));
        }
    }

    /// Pays `session`'s player each period of `contests` it was not paid that ended after `since`
    /// and a grace before `wall`, within `keep_weeks`, oldest first (module docs). A read or a
    /// payment that fails stops it, to pay again the next time.
    fn pay_contest(
        &mut self,
        store: &mut Store,
        session: SessionId,
        contests: &Contests,
        (since, wall): (i64, i64),
    ) {
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let account = member.account;
        let held = member.tally.as_ref().and_then(|t| t.contests_paid.clone());
        let read = || self.read_extra::<BTreeMap<i64, i64>>(store, account, PAID_KEY);
        let Some(mut paid) = held.or_else(read) else {
            warn!("a player's contests paid did not read; none pays");
            return;
        };
        self.keep_paid(session, &paid);
        let file = data();
        let after = since.max(wall - file.keep_weeks * WEEK_MS);
        let content = Arc::clone(self.registry.content());
        let mut marked = false;
        for reset in [1, 2] {
            let ended = ends_between(reset, after, wall - file.grace_s * 1000);
            let latest = ended.last().copied();
            for ends in ended {
                for (board, tiers) in contests.named(reset, ends) {
                    if paid.get(&board).is_some_and(|&at| at >= ends) {
                        continue;
                    }
                    paid.insert(board, ends);
                    marked = true;
                    let own = self.contest_standing(store, (board, tiers), ends, account, latest);
                    let own = match own {
                        Ok(own) => own,
                        Err(error) => {
                            warn!(board, %error, "a contest's ranking did not read; it pays later");
                            return;
                        }
                    };
                    let Some((rank, score)) = own else {
                        continue;
                    };
                    let keys: Vec<String> = earned(tiers, rank, score).cloned().collect();
                    if keys.is_empty() {
                        continue;
                    }
                    let name = content.leaderboards.boards.get(&board);
                    let name = name.map_or("", |board| board.name.as_str());
                    let score = format!("{:.0}", score.floor());
                    let text = [CONTEST_TEXT, name, &rank.to_string(), &score].map(str::to_owned);
                    let mark = serde_json::json!(paid);
                    let reward = Reward {
                        keys: &keys,
                        claiming: Claiming::Items,
                        text: Some(&text),
                        adjust: None,
                        extra: &[],
                        adhoc: &[],
                    };
                    match self.give_claim_with(store, account, reward, &[(PAID_KEY, &mark)]) {
                        Ok(gave) => {
                            marked = false;
                            self.keep_paid(session, &paid);
                            self.tell_gave(account, gave);
                        }
                        Err(_) => {
                            warn!(board, "a contest's tiers were not given; they pay later");
                            return;
                        }
                    }
                }
            }
        }
        if marked {
            let mark = serde_json::json!(paid);
            match store.profile().set_extras(account, &[(PAID_KEY, &mark)]) {
                Ok(()) => self.keep_paid(session, &paid),
                Err(error) => warn!(%error, "a player's contests paid were not kept"),
            }
        }
    }

    /// `account`'s rank and score on contest board `board` in its period that ended at `ends`;
    /// `None` when it has none. A board ranked live reads the standing kept at that end, kept
    /// first when `ends` is the `latest` ended (module docs).
    fn contest_standing(
        &mut self,
        store: &mut Store,
        (board, tiers): (i64, &[ContestTier]),
        ends: i64,
        account: AccountId,
        latest: Option<i64>,
    ) -> Result<Option<(i64, f64)>, StoreError> {
        if !self.boards.ranks_live(board) {
            let rows = self.contest_ranking(store, board, ends)?;
            let own = rows.iter().find(|row| row.id == account.0);
            return Ok(own.map(|row| (i64::from(row.rank), row.score)));
        }
        if latest == Some(ends) {
            self.keep_standing(store, (board, tiers), ends)?;
        }
        store.metrics().kept_standing(board, ends, account)
    }

    /// On the host that prunes the boards, once a period's grace passed: the standing of each
    /// board ranked live of the latest ended periods kept, if no host kept it (module docs).
    fn keep_standings(
        &mut self,
        store: &mut Store,
        contests: &Contests,
        (since, wall): (i64, i64),
    ) {
        let grace = data().grace_s * 1000;
        for reset in [1, 2] {
            let Some(&ends) = ends_between(reset, since, wall - grace).last() else {
                continue;
            };
            for (board, tiers) in contests.named(reset, ends) {
                if !self.boards.ranks_live(board) {
                    continue;
                }
                if let Err(error) = self.keep_standing(store, (board, tiers), ends) {
                    warn!(board, %error, "a contest's standing was not kept");
                }
            }
        }
    }

    /// Keeps contest board `board`'s standing at the period end `ends` as it ranks now, unless a
    /// host kept it already: each account that earns one of `tiers`, on a board of clubs each
    /// member of a placed club that pays (module docs), with the club's rank and score.
    fn keep_standing(
        &mut self,
        store: &mut Store,
        (board, tiers): (i64, &[ContestTier]),
        ends: i64,
    ) -> Result<(), StoreError> {
        if store.metrics().standing_kept(board, ends)? {
            return Ok(());
        }
        let rows = self.ranked(store, board, ends - 1)?;
        let placed = rows.iter().filter_map(|row| {
            let rank = i64::from(row.rank);
            earned(tiers, rank, row.score).next()?;
            Some((row.id, rank, row.score))
        });
        let mut kept: Vec<(AccountId, i64, f64)> = Vec::new();
        if self.boards.ranks_clubs(board) {
            if let Some(clubs) = &self.clubs {
                let book = clubs.read().unwrap_or_else(PoisonError::into_inner);
                for (club, rank, score) in placed {
                    let Some(club) = book.club(ClubId(club)) else {
                        continue;
                    };
                    let pays = |(_, member): &(&AccountId, &libretrv_world::clubs::Member)| {
                        member.primary
                            && member.rank.is_member()
                            && member.joined_at.saturating_mul(1000) < ends
                    };
                    let members = club.members.iter().filter(pays);
                    kept.extend(members.map(|(&account, _)| (account, rank, score)));
                }
            }
        } else {
            kept.extend(placed.map(|(account, rank, score)| (AccountId(account), rank, score)));
        }
        if store.metrics().keep_standing(board, ends, &kept)? {
            info!(
                board,
                ends,
                accounts = kept.len(),
                "a contest's standing kept at its end"
            );
        }
        Ok(())
    }

    /// Keeps `paid`, as the store holds it, on `session`'s tally.
    fn keep_paid(&mut self, session: SessionId, paid: &BTreeMap<i64, i64>) {
        let member = self.members.get_mut(&session);
        if let Some(tally) = member.and_then(|member| member.tally.as_mut()) {
            tally.contests_paid = Some(paid.clone());
        }
    }

    /// The ranking of contest board `board` in its period that ended at `ends`, read once: an
    /// ended period is frozen.
    fn contest_ranking(
        &mut self,
        store: &mut Store,
        board: i64,
        ends: i64,
    ) -> Result<Arc<Vec<BoardRow>>, StoreError> {
        if let Some(rows) = self.contest_rankings.get(&(board, ends)) {
            return Ok(Arc::clone(rows));
        }
        let rows = Arc::new(self.ranked(store, board, ends - 1)?);
        self.contest_rankings
            .insert((board, ends), Arc::clone(&rows));
        Ok(rows)
    }
}

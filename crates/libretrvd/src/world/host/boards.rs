//! The leaderboards trvd answers. A board is tracked when trvd has its source, a contest-only
//! one while a contest names it ([`super::Contests`]): an all-time `PlayerMetric` board ranks the
//! counters as the store keeps them; any other a score per player, kept as a slot of its tally
//! ([`Slot`]) and written with the counters. A slot holds its source's value (TRV or Geode mastery,
//! whose sum is board 100's, a class's
//! power rank, the week's best time on a Shadow Tower floor set, lower first, a delve kind's week's
//! best DelveDepth), or the gains in its
//! period (counters, weighted for a class's effort while it is active, experience, a class's
//! Paragon levels): see [`Source`]. A composite board sums its parts at the read. When a period
//! ends every member's slots are written and start again at 0 ([`WorldHost::roll_boards`]). A
//! request is answered from the store's rows with this world's members' unwritten values laid over,
//! a ranking kept `cache_ms` (data/leaderboards.yaml), and a session's requests past
//! `requests_per_s` with a burst of `request_burst` are answered Throttled without a read. Any
//! other board answers with no rows. A Friends request ranks the accounts it names and the player's
//! among themselves. Board 1100, Club Power Rank, ranks clubs, not players ([`WorldHost::club_ranked`]):
//! each live club by the sum of its best members' power ranks (data/clubs.yaml
//! `power_rank_members`, WIKI 50), read at the request, its answer's f10 set and its own row the
//! player's primary club's (FACT `FUN_140349be0`). A player keeps up to `favorites_max` favourite boards in its profile's `extra`
//! ([`FAVORITES_KEY`]), shown in its own 0x2D4 f1.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use libretrv_content::tables::{BoardSource, LeaderboardTable, player_metric};
use libretrv_entity::UpdateBuilder;
use libretrv_store::{AccountId, Ranked, Score, Standing, Store, StoreError};
use libretrv_world::SessionId;
use libretrv_world::crafting::next_reset;
use serde::Deserialize;
use tracing::{debug, warn};

use super::{Delivery, WorldHost, tally};
use crate::protocol::{self, BOARD_OK, BOARD_THROTTLED, BOARD_UNAVAILABLE, BoardRow};
use crate::world::net_event::{BoardAsk, BoardRequest};

const LEADERBOARDS_YAML: &str = include_str!("../../../../../data/leaderboards.yaml");
/// The profile `extra` key of a player's favourite boards.
pub(super) const FAVORITES_KEY: &str = "lb_favorites";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BoardsFile {
    requests_per_s: f64,
    request_burst: f64,
    cache_ms: u64,
    favorites_max: usize,
    pub(super) grace_s: i64,
    pub(super) keep_weeks: i64,
    pub(super) contests: super::contests::ContestsFile,
}

/// The built-in data/leaderboards.yaml.
pub(super) fn data() -> &'static BoardsFile {
    static DATA: LazyLock<BoardsFile> = LazyLock::new(|| {
        serde_norway::from_str(LEADERBOARDS_YAML).expect("data/leaderboards.yaml")
    });
    &DATA
}

/// Where a tracked board's scores are.
#[derive(Debug, Clone)]
enum Kept {
    /// The counter, as the store keeps it.
    Metric(usize),
    /// A score slot of the players' tallies.
    Slot(usize),
    /// The sum of its parts' (FACT `Composite`, INFERRED its kind 0 a sum).
    Sum(Vec<Kept>),
    /// The clubs, each by its members' power ranks (`ClubPowerRank`).
    Clubs,
}

/// What moves the score slots besides the counters, each a value its slots hold or a gain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Source {
    /// TRV mastery's experience in all.
    Mastery,
    /// Geode mastery's experience in all.
    GeodeMastery,
    /// Experience gained, in any class.
    Xp,
    /// A class's power rank, by its client number; only the active class's is live.
    PowerRank(i64),
    /// Paragon levels gained in a class.
    Paragon(i64),
    /// A clear's seconds of a Shadow Tower floor set (by `tower/floor_sets`' order) at a
    /// difficulty.
    Tower(i64, i64),
    /// The week's best DelveDepth value of a delve kind (0 public, 1 private, 2 challenge), as its
    /// `DelveRecord` keeps it (`super::delves::records`).
    DelveDepth(i64),
}

/// A score slot: its board, its `KLeaderboardResetType`, whether it holds its source's value
/// (`KLeaderboardScoreTrackingType` 0 AllTime) rather than its gains (1 New), and whether lower
/// ranks first.
#[derive(Debug, Clone, Copy)]
pub(super) struct Def {
    pub(super) board: i64,
    pub(super) reset: i64,
    held: bool,
    lower: bool,
}

/// A slot a counter's gains move, by `weight`, only while class `class` is active when one is
/// named.
#[derive(Debug, Clone, Copy)]
pub(super) struct Move {
    pub(super) slot: usize,
    pub(super) weight: f64,
    pub(super) class: Option<i64>,
}

/// The tracked boards (module docs), built from the install's leaderboards.
#[derive(Debug, Default)]
pub(crate) struct Boards {
    kept: BTreeMap<i64, Kept>,
    slots: Vec<Def>,
    /// Per counter, the slots its gains move.
    moves: Vec<Vec<Move>>,
    /// Per source, the slots it moves.
    fed: HashMap<Source, Vec<usize>>,
}

impl Boards {
    /// The tracked boards of `table`, its contest-only ones among them when `contested` names them.
    pub(crate) fn new(table: &LeaderboardTable, contested: &BTreeSet<i64>) -> Self {
        // FACT: tracking 0 AllTime, the source's value; 1 New, its gain in the period.
        const ALL_TIME: i64 = 0;
        const NEW: i64 = 1;
        let mut boards = Self {
            moves: vec![Vec::new(); tally::SLOTS],
            ..Self::default()
        };
        let counted = |metric: i64| usize::try_from(metric).ok().filter(|&m| tally::fed(m));
        // FACT the exe's metric, a class's Paragon levels.
        let paragon = player_metric("PrestigeLevels");
        let tracked = || {
            let boards = table.boards.values();
            boards.filter(|board| !board.contest_only || contested.contains(&board.id))
        };
        for board in tracked() {
            let slot = boards.slots.len();
            let source = match (&board.source, board.tracking) {
                (&BoardSource::PlayerMetric { metric }, tracking) => {
                    let Some(m) = counted(metric) else { continue };
                    match (board.reset, tracking) {
                        (0, ALL_TIME) => {
                            boards.kept.insert(board.id, Kept::Metric(m));
                            continue;
                        }
                        (1 | 2, NEW) => boards.moves[m].push(Move {
                            slot,
                            weight: 1.0,
                            class: None,
                        }),
                        _ => continue,
                    }
                    None
                }
                (BoardSource::MetricCollection { class, weights }, NEW) => {
                    let class = Some(*class);
                    for (m, weight) in weights.iter().filter_map(|&(m, w)| Some((counted(m)?, w))) {
                        boards.moves[m].push(Move {
                            slot,
                            weight,
                            class,
                        });
                    }
                    None
                }
                (&BoardSource::ClassMetric { metric, class }, NEW) if Some(metric) == paragon => {
                    Some(Source::Paragon(class))
                }
                (BoardSource::XpAllClasses, NEW) => Some(Source::Xp),
                (BoardSource::MetaExperience, ALL_TIME) => Some(Source::Mastery),
                (BoardSource::GeodeMetaExperience, ALL_TIME) => Some(Source::GeodeMastery),
                (&BoardSource::PowerRankClass { class }, ALL_TIME) => {
                    Some(Source::PowerRank(class))
                }
                (&BoardSource::Tower { set, difficulty }, ALL_TIME) => {
                    Some(Source::Tower(set, difficulty))
                }
                (&BoardSource::DelveDepth { kind }, ALL_TIME) => Some(Source::DelveDepth(kind)),
                (BoardSource::ClubPowerRank, _) => {
                    boards.kept.insert(board.id, Kept::Clubs);
                    continue;
                }
                _ => continue,
            };
            if let Some(source) = source {
                boards.fed.entry(source).or_default().push(slot);
            }
            boards.slots.push(Def {
                board: board.id,
                reset: board.reset,
                held: board.tracking == ALL_TIME,
                // Ours: the quickest clear first.
                lower: matches!(board.source, BoardSource::Tower { .. }),
            });
            boards.kept.insert(board.id, Kept::Slot(slot));
        }
        for board in tracked() {
            let BoardSource::Composite {
                boards: parts,
                how: 0,
            } = &board.source
            else {
                continue;
            };
            let parts = parts
                .iter()
                .filter_map(|part| boards.kept.get(part).cloned());
            let parts: Vec<Kept> = parts.collect();
            if !parts.is_empty() {
                boards.kept.insert(board.id, Kept::Sum(parts));
            }
        }
        boards
    }

    /// The slots `metric`'s gains move.
    pub(super) fn moves(&self, metric: usize) -> &[Move] {
        self.moves.get(metric).map_or(&[], Vec::as_slice)
    }

    /// The slots `source` moves.
    pub(super) fn fed(&self, source: Source) -> &[usize] {
        self.fed.get(&source).map_or(&[], Vec::as_slice)
    }

    /// The slots of a player at `wall`, in their periods then, with the scores `stored` of them.
    pub(super) fn slots_at(&self, wall: i64, stored: &[Score]) -> Vec<Slot> {
        let slot = |def: &Def| {
            let ends = next_reset(def.reset, wall).unwrap_or_default();
            let row = stored
                .iter()
                .find(|s| s.board == def.board && s.period_ends == ends);
            Slot {
                score: row.map_or(0.0, |row| row.score),
                ends,
                dirty: false,
            }
        };
        self.slots.iter().map(slot).collect()
    }

    /// The `KLeaderboardResetType` of tracked board `board`, kept as slots.
    pub(super) fn reset(&self, board: i64) -> Option<i64> {
        self.kept_reset(self.kept.get(&board)?)
    }

    /// Whether tracked board `board` ranks clubs (`ClubPowerRank`) rather than players.
    pub(super) fn ranks_clubs(&self, board: i64) -> bool {
        matches!(self.kept.get(&board), Some(Kept::Clubs))
    }

    /// Whether tracked board `board` ranks what stands now, whatever the period asked: the clubs,
    /// or a board that never resets (a contest pays it from a kept standing, `super::contests`).
    pub(super) fn ranks_live(&self, board: i64) -> bool {
        self.ranks_clubs(board) || self.reset(board) == Some(0)
    }

    /// The reset of `kept`: a slot's, or the one all a sum's parts share.
    fn kept_reset(&self, kept: &Kept) -> Option<i64> {
        match kept {
            Kept::Slot(slot) => Some(self.slots[*slot].reset),
            Kept::Sum(parts) => {
                let mut resets = parts.iter().map(|part| self.kept_reset(part));
                let first = resets.next()??;
                resets.all(|reset| reset == Some(first)).then_some(first)
            }
            _ => None,
        }
    }

    /// Slot `slot`.
    pub(super) fn def(&self, slot: usize) -> Def {
        self.slots[slot]
    }

    /// The first end of a slot's period after `wall`; `i64::MAX` for none.
    fn next_end(&self, wall: i64) -> i64 {
        let ends = self
            .slots
            .iter()
            .filter_map(|def| next_reset(def.reset, wall));
        ends.min().unwrap_or(i64::MAX)
    }
}

/// One player's score of a daily or weekly board: its gains since the period that ends at `ends`
/// began, and whether it changed since it was written.
#[derive(Debug, Clone, Copy)]
pub(super) struct Slot {
    pub(super) score: f64,
    pub(super) ends: i64,
    pub(super) dirty: bool,
}

impl Slot {
    /// Its row of `board`, risen at `wall`.
    pub(super) fn row(&self, board: i64, wall: i64) -> Score {
        Score {
            board,
            period_ends: self.ends,
            score: self.score,
            at: wall,
        }
    }

    /// Moves it by its source's `value` as `def` scores it: held, the lower when it ranks lower
    /// first; else added, when a gain.
    pub(super) fn score(&mut self, def: Def, value: f64) {
        let score = match (def.held, def.lower) {
            (true, true) if self.score > 0.0 && self.score <= value => return,
            (true, _) => value,
            (false, _) if value > 0.0 => self.score + value,
            (false, _) => return,
        };
        if score != self.score {
            (self.score, self.dirty) = (score, true);
        }
    }

    /// Starts its period again at 0 when it ended by `wall`, the next one of `reset`.
    pub(super) fn roll(&mut self, reset: i64, wall: i64) {
        if self.ends != 0 && wall >= self.ends {
            let ends = next_reset(reset, wall).unwrap_or_default();
            *self = Self {
                score: 0.0,
                ends,
                dirty: false,
            };
        }
    }
}

/// `rows`, in their order, with their positions from 1 and their shown ranks, which equal scores
/// share (1, 1, 3).
fn numbered(mut rows: Vec<BoardRow>) -> Vec<BoardRow> {
    for at in 0..rows.len() {
        let tied = at > 0 && rows[at - 1].score == rows[at].score;
        let position = i32::try_from(at + 1).unwrap_or(i32::MAX);
        rows[at].rank = if tied { rows[at - 1].rank } else { position };
        rows[at].position = position;
    }
    rows
}

/// A session's leaderboard requests, as a bucket of `request_burst` that fills at
/// `requests_per_s`.
#[derive(Debug, Default)]
pub(super) struct Asks {
    left: f64,
    at: Option<Instant>,
}

impl Asks {
    /// Whether a request at `now` is within the limit, taking it.
    fn take(&mut self, now: Instant) -> bool {
        let file = data();
        let filled = self.at.map_or(file.request_burst, |at| {
            let since = now.saturating_duration_since(at).as_secs_f64();
            self.left + since * file.requests_per_s
        });
        let left = filled.min(file.request_burst);
        let taken = left >= 1.0;
        (self.left, self.at) = (left - f64::from(u8::from(taken)), Some(now));
        taken
    }
}

impl WorldHost {
    /// Answers `session`'s leaderboard request `asked` (module docs), with one
    /// `WORLD_LEADERBOARD_ENTRIES`.
    pub(crate) fn board(
        &mut self,
        store: &mut Store,
        session: SessionId,
        asked: BoardRequest,
        now: Instant,
    ) {
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        let account = member.account.0;
        let head = |size| (asked.request, asked.board, size);
        if !member.asks.take(now) {
            let answer = protocol::board_entries(head(0), &[], None, BOARD_THROTTLED);
            self.deliver_frame(session, vec![answer], Delivery::Reliable);
            return;
        }
        let ranking = if self.boards.kept.contains_key(&asked.board) {
            self.ranking(store, asked.board, now)
        } else {
            Ok(Arc::default())
        };
        let answer = match ranking {
            Ok(rows) => {
                let rows = match &asked.ask {
                    BoardAsk::Friends(ids) => {
                        let among = rows
                            .iter()
                            .filter(|r| r.id == account || ids.contains(&r.id));
                        Arc::new(numbered(among.cloned().collect()))
                    }
                    _ => rows,
                };
                let clubs = matches!(self.boards.kept.get(&asked.board), Some(Kept::Clubs));
                // A club board's own row is the player's primary club's (FACT `FUN_140349be0`).
                let mine = if clubs {
                    self.club_badge(AccountId(account))
                        .primary
                        .map_or(0, |(club, _)| club.0)
                } else {
                    account
                };
                let own = rows.iter().position(|row| row.id == mine);
                let last = rows.len();
                let span = match asked.ask {
                    BoardAsk::Page(first, end) => {
                        let first = usize::try_from(first.max(1) - 1).unwrap_or_default();
                        first..usize::try_from(end).unwrap_or_default()
                    }
                    BoardAsk::Radius(radius) => {
                        let radius = usize::try_from(radius).unwrap_or_default();
                        let from = own.map_or(0, |own| own.saturating_sub(radius));
                        let to = own.map_or(radius.saturating_mul(2), |own| own + radius);
                        from..to.saturating_add(1)
                    }
                    BoardAsk::Friends(_) => 0..last,
                };
                let span = span.start.min(last)..span.end.clamp(span.start.min(last), last);
                debug!(rows = span.len(), of = last, "a leaderboard answered");
                let size = i32::try_from(last).unwrap_or(i32::MAX);
                let own = own.map(|own| &rows[own]);
                if clubs {
                    protocol::club_board_entries(head(size), &rows[span], own)
                } else {
                    protocol::board_entries(head(size), &rows[span], own, BOARD_OK)
                }
            }
            Err(error) => {
                warn!(%error, "a leaderboard's ranking did not read");
                protocol::board_entries(head(0), &[], None, BOARD_UNAVAILABLE)
            }
        };
        self.deliver_frame(session, vec![answer], Delivery::Reliable);
    }

    /// Each account's score above 0 of `kept` at `wall`, from the store with this world's
    /// members' values laid over; a sum's, its parts' added, risen at the latest part's rise.
    fn standings(
        &mut self,
        store: &mut Store,
        kept: &Kept,
        wall: i64,
    ) -> Result<HashMap<AccountId, Standing>, StoreError> {
        let (ranked, ends) = match *kept {
            Kept::Metric(m) => (Ranked::Metric(m as i64), 0),
            Kept::Slot(slot) => {
                let def = self.boards.def(slot);
                let period_ends = next_reset(def.reset, wall).unwrap_or_default();
                let board = def.board;
                (Ranked::Board { board, period_ends }, period_ends)
            }
            // The clubs rank by `club_ranked`, never as accounts.
            Kept::Clubs => return Ok(HashMap::new()),
            Kept::Sum(ref parts) => {
                let mut sum: HashMap<AccountId, Standing> = HashMap::new();
                for part in parts {
                    for (account, part) in self.standings(store, part, wall)? {
                        let none = Standing {
                            score: 0.0,
                            ..part.clone()
                        };
                        let held = sum.entry(account).or_insert(none);
                        (held.score, held.at) = (held.score + part.score, held.at.max(part.at));
                    }
                }
                return Ok(sum);
            }
        };
        let stored = store.metrics().ranking(ranked)?;
        let mut by_account: HashMap<_, Standing> =
            stored.into_iter().map(|s| (s.account, s)).collect();
        for member in self.members.values() {
            let Some(tally) = &member.tally else {
                continue;
            };
            let score = match *kept {
                Kept::Metric(m) => tally.values()[m] as f64,
                // A member's slot of another period leaves the stored row as it is.
                Kept::Slot(slot) => match tally.slot(slot).filter(|s| s.ends == ends) {
                    Some(held) => held.score,
                    None => continue,
                },
                Kept::Sum(_) | Kept::Clubs => unreachable!("a sum is returned above"),
            };
            if score <= 0.0 {
                by_account.remove(&member.account);
                continue;
            }
            let held = by_account.get(&member.account).map(|s| s.score);
            if held != Some(score) {
                let name = match by_account.remove(&member.account) {
                    Some(stored) => stored.name,
                    None => store
                        .accounts()
                        .get(member.account)?
                        .and_then(|a| a.display_name),
                };
                let (account, at) = (member.account, wall);
                let standing = Standing {
                    account,
                    name,
                    score,
                    at,
                };
                by_account.insert(account, standing);
            }
        }
        Ok(by_account)
    }

    /// The ranking of tracked board `board` now, kept `cache_ms`: higher first (a Shadow Tower
    /// time lower first), a tie to the earlier rise, then the lower account.
    fn ranking(
        &mut self,
        store: &mut Store,
        board: i64,
        now: Instant,
    ) -> Result<Arc<Vec<BoardRow>>, StoreError> {
        let keep = Duration::from_millis(data().cache_ms);
        if let Some((at, rows)) = self.rankings.get(&board)
            && now < *at + keep
        {
            return Ok(Arc::clone(rows));
        }
        let wall = self.registry.wall_ms(now);
        let rows = Arc::new(self.ranked(store, board, wall)?);
        self.rankings.insert(board, (now, Arc::clone(&rows)));
        Ok(rows)
    }

    /// The ranking of tracked board `board` in its period at `wall`, as [`WorldHost::ranking`]
    /// orders it (and `boards.show`).
    pub(crate) fn ranked(
        &mut self,
        store: &mut Store,
        board: i64,
        wall: i64,
    ) -> Result<Vec<BoardRow>, StoreError> {
        let boards = Arc::clone(&self.boards);
        let kept = &boards.kept[&board];
        if matches!(kept, Kept::Clubs) {
            return self.club_ranked(store);
        }
        let standings = self.standings(store, kept, wall)?.into_values();
        let mut standings: Vec<Standing> = standings.collect();
        let lower = matches!(*kept, Kept::Slot(slot) if boards.def(slot).lower);
        let by_score = |a: &Standing, b: &Standing| {
            if lower {
                a.score.total_cmp(&b.score)
            } else {
                b.score.total_cmp(&a.score)
            }
        };
        standings.sort_by(|a, b| {
            by_score(a, b)
                .then(a.at.cmp(&b.at))
                .then(a.account.cmp(&b.account))
        });
        let rows = standings.into_iter().map(|standing| BoardRow {
            id: standing.account.0,
            score: standing.score,
            position: 0,
            rank: 0,
            name: protocol::account_name(standing.name.as_deref(), standing.account.0),
        });
        Ok(numbered(rows.collect()))
    }

    /// Board 1100's ranking (module docs): each live club with a score above 0, higher first, then
    /// the lower club id, named by the club's name. A member's power rank is its live class's in
    /// this world, else the one its club roster keeps from its last world entry (part D's member
    /// f12, when above 0), else the stored one of the class whose power rank rose last (WIKI: the
    /// class of its last world change, login or logout).
    pub(super) fn club_ranked(&mut self, store: &mut Store) -> Result<Vec<BoardRow>, StoreError> {
        let Some(clubs) = self.clubs.clone() else {
            return Ok(Vec::new());
        };
        let mut ranks: HashMap<AccountId, (i64, f64)> = HashMap::new();
        let classes = (self.boards.fed.iter())
            .filter(|(source, _)| matches!(source, Source::PowerRank(_)))
            .flat_map(|(_, slots)| slots.iter().map(|&slot| self.boards.def(slot).board));
        for board in classes.collect::<Vec<_>>() {
            let stored = store.metrics().ranking(Ranked::Board {
                board,
                period_ends: 0,
            })?;
            for standing in stored {
                let held = ranks.entry(standing.account).or_insert((i64::MIN, 0.0));
                if (standing.at, standing.score) > (held.0, held.1) {
                    *held = (standing.at, standing.score);
                }
            }
        }
        let live: Vec<(AccountId, SessionId)> = (self.members.iter())
            .map(|(&session, member)| (member.account, session))
            .collect();
        let mut live_ranks: HashMap<AccountId, f64> = HashMap::new();
        for (account, session) in live {
            if let Some(rank) = self.registry.power_rank(session) {
                live_ranks.insert(account, rank as f64);
            }
        }
        let book = clubs
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let scored = book.clubs().map(|club| {
            let members = (club.members.iter()).filter(|(_, member)| member.rank.is_member());
            let held = members.filter_map(|(account, member)| {
                let kept = (member.power_rank > 0).then_some(member.power_rank as f64);
                (live_ranks.get(account).copied())
                    .or(kept)
                    .or_else(|| Some(ranks.get(account)?.1))
            });
            let score = book.data().club_power_rank(held.collect());
            BoardRow {
                id: club.id.0,
                score,
                position: 0,
                rank: 0,
                name: club.name.clone(),
            }
        });
        let mut rows: Vec<BoardRow> = scored.filter(|row| row.score > 0.0).collect();
        rows.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.id.cmp(&b.id)));
        Ok(numbered(rows))
    }

    /// At the end of a board's period, every member's scores written, then started again at 0,
    /// and the scores of old periods removed.
    pub(super) fn roll_boards(&mut self, store: &mut Store, now: Instant) {
        let wall = self.registry.wall_ms(now);
        if self.boards_end.is_some_and(|end| wall < end) {
            return;
        }
        if self.boards_end.is_some() {
            self.write_tallies(store, None);
            let tallies = self.members.values_mut().filter_map(|m| m.tally.as_mut());
            tallies.for_each(|tally| tally.roll(wall));
            self.rankings.clear();
            self.contest_rankings.clear();
            self.prune_boards(store, wall);
        }
        // The contests of an ended period pay after the grace (`super::contests`).
        self.contests_at = Some(wall + data().grace_s * 1000);
        self.boards_end = Some(self.boards.next_end(wall));
    }

    /// Moves `session`'s player's scores of `source` by `value` ([`Slot::score`]).
    pub(super) fn score(&mut self, session: SessionId, source: Source, value: f64) {
        let member = self.members.get_mut(&session);
        if let Some(tally) = member.and_then(|member| member.tally.as_mut()) {
            tally.score(source, value);
        }
    }

    /// `session`'s player ticked board `board` Favorite (`add`) or unticked it at `now` (module
    /// docs): kept when it changes, then its own 0x2D4 told. A tick past the requests' limit is
    /// dropped.
    pub(crate) fn favorite(
        &mut self,
        store: &mut Store,
        session: SessionId,
        (board, add): (i64, bool),
        now: Instant,
    ) {
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        if !member.asks.take(now) {
            return;
        }
        let (account, entity) = (member.account, member.entity);
        let Some(mut favorites) = self.read_extra::<Vec<i64>>(store, account, FAVORITES_KEY) else {
            warn!("a player's favourite boards did not read; left as they were");
            return;
        };
        match (add, favorites.contains(&board)) {
            (true, false) if favorites.len() < data().favorites_max => favorites.push(board),
            (false, true) => favorites.retain(|&id| id != board),
            _ => return,
        }
        let value = serde_json::json!(favorites);
        if let Err(error) = store
            .profile()
            .set_extras(account, &[(FAVORITES_KEY, &value)])
        {
            warn!(%error, "a player's favourite boards were not stored");
            return;
        }
        match protocol::board_favorites_delta(&favorites) {
            Ok(delta) => {
                let mut update = UpdateBuilder::new();
                update.push_delta(&delta);
                let update = protocol::entity_update(entity.0, &[update.bytes()]);
                self.deliver_frame(session, vec![update], Delivery::Reliable);
            }
            Err(error) => warn!(%error, "a player's favourite boards were not told"),
        }
    }

    /// The period of tracked board `board` an admin names (`boards.show`, `boards.clear`): the
    /// current one, or with `last` the one before; with `kept`, one whose scores the store keeps is
    /// refused.
    pub(crate) fn board_period(
        &self,
        board: i64,
        last: bool,
        kept: bool,
    ) -> Result<(i64, i64), String> {
        let wall = self.registry.wall_ms(Instant::now());
        let reset = match self.boards.kept.get(&board) {
            None => return Err(format!("board {board} is not tracked")),
            Some(Kept::Slot(slot)) => {
                let def = self.boards.def(*slot);
                if kept && def.held && def.reset == 0 {
                    return Err(format!(
                        "board {board} ranks a stored mastery or power rank: change that"
                    ));
                }
                def.reset
            }
            Some(Kept::Metric(m)) if kept => {
                return Err(format!("board {board} ranks counter {m}: use metrics.set"));
            }
            Some(Kept::Sum(_)) if kept => {
                return Err(format!("board {board} sums other boards: clear those"));
            }
            Some(Kept::Clubs) => {
                return Err(format!(
                    "board {board} ranks clubs by their members' power ranks"
                ));
            }
            Some(_) => 0,
        };
        match next_reset(reset, wall) {
            None if last => Err(format!("board {board} never resets")),
            None => Ok((0, wall)),
            // The periods of a board are of one length.
            Some(ends) if last => {
                let before = 2 * ends - next_reset(reset, ends).unwrap_or(ends);
                Ok((before, before - 1))
            }
            Some(ends) => Ok((ends, wall)),
        }
    }

    /// `boards.clear` of the board `board` kept as slots, in its period ending at `ends`: every
    /// member's score, or `account`'s alone, at 0 and unwritten, its ranking forgotten.
    pub(crate) fn clear_board(&mut self, board: i64, ends: i64, account: Option<AccountId>) {
        let Some(&Kept::Slot(slot)) = self.boards.kept.get(&board) else {
            return;
        };
        let members = self.members.values_mut();
        let members = members.filter(|m| account.is_none_or(|only| m.account == only));
        for tally in members.filter_map(|m| m.tally.as_mut()) {
            tally.clear(slot, ends);
        }
        self.rankings.remove(&board);
        let contests = &mut self.contest_rankings;
        contests.retain(|&(cleared, _), _| cleared != board);
    }

    /// Keeps `session`'s player's active class on its tally, for the class's effort, and scores
    /// its power rank there, the class's alone being live: at the join, a switch and a change.
    pub(super) fn follow_class(&mut self, session: SessionId) {
        let world = self.registry.world_of(session);
        let view = world.and_then(|world| self.registry.instance(world)?.player(session));
        let class = view.and_then(|view| self.classes.wire(view.class));
        let rank = self.registry.power_rank(session);
        let member = self.members.get_mut(&session);
        if let Some(tally) = member.and_then(|member| member.tally.as_mut()) {
            tally.set_class(class);
            if let (Some(class), Some(rank)) = (class, rank) {
                tally.score(Source::PowerRank(class), rank as f64);
            }
        }
    }
}

//! The rested pool's host side (`libretrv_world::rested`, data/tuning.yaml `xp.rested`): each
//! member holds its account's pool ([`Pool`]), read at the join from its profile's `extra`
//! ([`RESTED_KEY`]) and refilled by the time away when the join begins a new login, drained at
//! each think while its world is of no paused kind, and kept at its leave and at each step. A
//! step's change sets its modifier ([`Granted::Rested`]), told as a restat, and its texts
//! (`WORLD_LOCALIZED_NOTICE`); the pool's effect shows from the join, or an admin's set, to the
//! pool's end, and goes when it is spent.

use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_codec::RawMessage;
use libretrv_content::tables::Modifier;
use libretrv_store::{AccountId, Actor, Store, StoreError, WorldId, WorldKind};
use libretrv_world::SessionId;
use libretrv_world::rested::{Rested, share};
use libretrv_world::stats::Granted;
use serde::{Deserialize, Serialize};
use tracing::{debug, warn};

use super::{Delivery, Direct, WorldHost};
use crate::protocol;

/// The key of `profile_meta`'s `extra` under which trvd keeps an account's rested pool.
pub(crate) const RESTED_KEY: &str = "rested";

/// A pool as the store keeps it: its milliseconds left at `at_ms` on the wall clock, in the
/// login `login` (`lootbox::login_ms`).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
struct KeptRested {
    left_ms: u64,
    at_ms: i64,
    #[serde(default)]
    login: Option<u64>,
}

/// A member's pool.
#[derive(Debug, Clone, Copy)]
pub(super) struct Pool {
    /// Its milliseconds left at `at`.
    left_ms: u64,
    at: Instant,
    /// The step its player's sheet holds: `None` while it is spent or paused.
    step: Option<usize>,
}

/// An account's pool, as an admin's `rested.set` shows it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RestedShown {
    /// Its milliseconds left: a player's in a world now, else what its next login finds.
    pub(crate) left_ms: u64,
    /// The Experience Gain its step pays in a world of no paused kind, in percent.
    pub(crate) percent: f32,
    /// Whether its player is in a world that pauses it.
    pub(crate) paused: bool,
    /// Whether its player is in a world.
    pub(crate) online: bool,
}

impl WorldHost {
    /// The pool of `account` joining `world` at `now` in the login `login`, and the modifiers its
    /// seed takes (module docs): a new account's full, a new login's refilled by the time away.
    pub(super) fn rested_at_join(
        &self,
        store: &mut Store,
        (account, world): (AccountId, WorldId),
        login: Option<u64>,
        now: Instant,
    ) -> (Pool, Vec<Modifier>) {
        let content = Arc::clone(self.registry.content());
        let rested = &content.data.tuning().xp.rested;
        let kept: Option<KeptRested> = self.stored_extra(store, account, RESTED_KEY);
        let left_ms = match kept {
            None => rested.full_ms(),
            Some(kept) if login.is_some() && kept.login == login => {
                kept.left_ms.min(rested.full_ms())
            }
            Some(kept) => {
                let away = self.registry.wall_ms(now).saturating_sub(kept.at_ms);
                rested.refilled(kept.left_ms, away)
            }
        };
        let kind = match self.registry.instance(world) {
            Some(instance) => Some(instance.kind()),
            None => store.worlds().get(world).ok().flatten().map(|row| row.kind),
        };
        let paused = kind.is_none_or(|kind| rested.paused_in(kind));
        let step = if paused {
            None
        } else {
            rested.step_of(left_ms)
        };
        let modifiers = rested.modifiers(step, share(&content.prefabs, &rested.effect));
        let pool = Pool {
            left_ms,
            at: now,
            step,
        };
        (pool, modifiers)
    }

    /// The texts and the effect of `session`'s pool at its join at `now`, when it pays there.
    pub(super) fn show_rested_at_join(&mut self, session: SessionId, now: Instant) -> Vec<Direct> {
        let Some(pool) = self.members.get(&session).map(|member| member.rested) else {
            return Vec::new();
        };
        let Some(step) = pool.step else {
            return Vec::new();
        };
        let content = Arc::clone(self.registry.content());
        let rested = &content.data.tuning().xp.rested;
        let mut direct: Vec<Direct> = (notices(rested, step).into_iter())
            .map(Direct::Message)
            .collect();
        let left = Duration::from_millis(pool.left_ms);
        let shown = (self.registry).show_rested(session, &rested.effect, left, now);
        direct.extend(self.route(shown, Some(session)));
        direct
    }

    /// Each member's pool drained to `now` where its world pays it, and a member whose step
    /// changed given its new one ([`WorldHost::restep`]).
    pub(super) fn follow_rested(&mut self, store: &mut Store, now: Instant) {
        let content = Arc::clone(self.registry.content());
        let rested = &content.data.tuning().xp.rested;
        let sessions: Vec<SessionId> = self.members.keys().copied().collect();
        let mut stepped = Vec::new();
        for session in sessions {
            let paused = self.rested_paused(rested, session);
            let Some(member) = self.members.get_mut(&session) else {
                continue;
            };
            let pool = &mut member.rested;
            if paused {
                pool.at = now;
            } else {
                // Whole milliseconds, the rest left for the next think's.
                let ran = ran_ms(pool, now);
                pool.left_ms = pool.left_ms.saturating_sub(ran);
                pool.at += Duration::from_millis(ran);
            }
            let step = if paused {
                None
            } else {
                rested.step_of(pool.left_ms)
            };
            if step != pool.step {
                stepped.push(session);
            }
        }
        for session in stepped {
            self.restep(store, session, now, false);
        }
    }

    /// Gives `session`'s player the step its pool pays at `now`: its modifier, its texts while it
    /// pays, its effect when it starts to pay or `reshow` (a new end), the effect gone when it
    /// pays no more; and keeps the pool.
    fn restep(&mut self, store: &mut Store, session: SessionId, now: Instant, reshow: bool) {
        let content = Arc::clone(self.registry.content());
        let rested = &content.data.tuning().xp.rested;
        let paused = self.rested_paused(rested, session);
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        let pool = &mut member.rested;
        let was = pool.step;
        pool.step = if paused {
            None
        } else {
            rested.step_of(pool.left_ms)
        };
        let (step, left) = (pool.step, Duration::from_millis(pool.left_ms));
        let modifiers = rested.modifiers(step, share(&content.prefabs, &rested.effect));
        match self
            .registry
            .set_granted(session, Granted::Rested, modifiers)
        {
            Ok(events) => {
                self.route(events, None);
            }
            Err(error) => debug!(session = %session, %error, "no rested step to set"),
        }
        let shown = match step {
            Some(step) => {
                self.deliver_frame(session, notices(rested, step), Delivery::Reliable);
                if was.is_none() || reshow {
                    (self.registry).show_rested(session, &rested.effect, left, now)
                } else {
                    Vec::new()
                }
            }
            None => self.registry.hide_rested(session),
        };
        self.route(shown, None);
        self.keep_rested(store, session, now);
    }

    /// Keeps `session`'s pool as it is at `now` ([`RESTED_KEY`]), with the wall clock and its
    /// login, so that the next login refills it by the time since: at its leave and each step.
    pub(super) fn keep_rested(&self, store: &mut Store, session: SessionId, now: Instant) {
        let content = Arc::clone(self.registry.content());
        let paused = self.rested_paused(&content.data.tuning().xp.rested, session);
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let pool = &member.rested;
        let kept = KeptRested {
            left_ms: if paused {
                pool.left_ms
            } else {
                drained(pool, now)
            },
            at_ms: self.registry.wall_ms(now),
            login: member.login,
        };
        if let Err(error) = self.store_extra(store, member.account, RESTED_KEY, &kept) {
            warn!(%error, "a player's rested pool was not stored");
        }
    }

    /// An admin's `rested.set` of `account`'s pool: with `minutes`, set to that much at most
    /// full, kept, and shown at once to its player in a world. Returns the pool.
    ///
    /// # Errors
    ///
    /// The store's, when the pool of an account in no world cannot be kept.
    pub(crate) fn set_rested(
        &mut self,
        store: &mut Store,
        actor: Actor,
        account: AccountId,
        minutes: Option<u32>,
    ) -> Result<RestedShown, StoreError> {
        let content = Arc::clone(self.registry.content());
        let rested = &content.data.tuning().xp.rested;
        let set = minutes.map(|minutes| (u64::from(minutes) * 60_000).min(rested.full_ms()));
        let now = Instant::now();
        let session = self.session_of_account(account);
        let online = session.filter(|session| self.members.contains_key(session));
        let (left_ms, paused) = match online {
            Some(session) => {
                self.follow_rested(store, now);
                let paused = self.rested_paused(rested, session);
                if let (Some(left), Some(member)) = (set, self.members.get_mut(&session)) {
                    member.rested.left_ms = left;
                    member.rested.at = now;
                    self.restep(store, session, now, true);
                }
                let left = self.members.get(&session).map_or(0, |m| m.rested.left_ms);
                (left, paused)
            }
            None => {
                let kept: Option<KeptRested> = self.stored_extra(store, account, RESTED_KEY);
                let wall = self.registry.wall_ms(now);
                let left = kept.map_or(rested.full_ms(), |kept| {
                    rested.refilled(kept.left_ms, wall.saturating_sub(kept.at_ms))
                });
                if let Some(left) = set {
                    let kept = KeptRested {
                        left_ms: left,
                        at_ms: wall,
                        login: None,
                    };
                    self.store_extra(store, account, RESTED_KEY, &kept)?;
                }
                (set.unwrap_or(left), false)
            }
        };
        if minutes.is_some() {
            super::progress::audit_progress(store, actor, "rested.set", account, "");
        }
        Ok(RestedShown {
            left_ms,
            percent: rested.percent(rested.step_of(left_ms)),
            paused,
            online: online.is_some(),
        })
    }

    /// Whether `session`'s world pauses the pool: one of `rested`'s paused kinds, or none.
    fn rested_paused(&self, rested: &Rested, session: SessionId) -> bool {
        let world = self.registry.world_of(session);
        let kind: Option<WorldKind> = world
            .and_then(|world| self.registry.instance(world))
            .map(|instance| instance.kind());
        kind.is_none_or(|kind| rested.paused_in(kind))
    }
}

/// `pool`'s milliseconds left at `now`, drained since it was brought up to date.
fn drained(pool: &Pool, now: Instant) -> u64 {
    pool.left_ms.saturating_sub(ran_ms(pool, now))
}

/// The whole milliseconds from `pool`'s `at` to `now`.
fn ran_ms(pool: &Pool, now: Instant) -> u64 {
    let ran = now.saturating_duration_since(pool.at).as_millis();
    u64::try_from(ran).unwrap_or(u64::MAX)
}

/// The `WORLD_LOCALIZED_NOTICE`s of `step`'s texts ([`Rested::texts`]).
fn notices(rested: &Rested, step: usize) -> Vec<RawMessage> {
    let texts = rested.texts(step).into_iter();
    let notice = |(locale, key, text): (String, String, String)| {
        protocol::localized_notice(&locale, &key, &text)
    };
    texts.map(notice).collect()
}

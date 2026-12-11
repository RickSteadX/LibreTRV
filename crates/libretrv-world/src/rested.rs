//! The rested pool (data/tuning.yaml `xp.rested`, ours: the owner's "xp bursts during shorter
//! sessions that would scale into regular xp rate later", 2026-12-11): a burst of Experience Gain
//! each account holds for the start of its play, tapering to the regular rate.
//!
//! - It holds `steps.len() × step_minutes` of play, 60 minutes as shipped. While its player is
//!   in a world of no `paused` kind it drains with the clock, and the player's sheet holds one
//!   ExperienceBoost Add modifier ([`Source::Rested`](crate::stats::Source::Rested)) of the
//!   step its spent time falls in: `steps[i]` while `i` to `i + 1` steps of it are gone
//!   ([`Rested::step_of`]). Every grant through the experience factor counts it, as every
//!   Experience Gain source adds (FACT `StatSheet::experience_factor`; WIKI): kills, clears,
//!   adventures, quests, the golden thread, delves and Dark Hearts; coins and admin grants do not.
//! - Away it refills `refill_per_hour` minutes an hour ([`Rested::refilled`]), from its last leave
//!   to a new login's first join; never online, nor between the worlds of one login. A new account
//!   starts full.
//! - It shows as the install effect `effect` on its player, ending with the pool
//!   ([`Registry::show_rested`]), under the effect's own name and description keys
//!   ([`text_keys`]), which the host redefines with `name` and `description` at each step, as it
//!   does a custom item's (`crate::custom_items`). The effect's own Experience Gain
//!   ([`share`]) comes off the step's modifier, so the sheet's sum is the step's (ours). That the
//!   client shows its icon, countdown and new texts is INFERRED: the owner checks it in game.
//!
//! The host (trvd's `world/host/rested.rs`) keeps each pool and drains it; this module holds the
//! rules.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::{EffectDetail, Modifier, Prefabs};
use libretrv_store::WorldKind;
use serde::{Deserialize, Deserializer};

use crate::events::{Outgoing, SessionId};
use crate::instance::Instance;
use crate::registry::Registry;
use crate::stats::{EXPERIENCE_BOOST, op};

/// The label of the pool's modifier (ours).
pub const RESTED_LABEL: &str = "rested";

/// One minute in milliseconds.
const MINUTE_MS: f64 = 60_000.0;

/// The rested pool's rules (tuning.yaml's `xp.rested`, module docs).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rested {
    /// The Experience Gain of each step in percent, the first while the pool is full; none turns
    /// the pool off.
    pub steps: Vec<f32>,
    /// How long each step lasts, in minutes of play.
    pub step_minutes: f64,
    /// The minutes it refills for each hour away.
    pub refill_per_hour: f64,
    /// The world kinds where it neither drains nor pays.
    #[serde(deserialize_with = "world_kinds")]
    pub paused: Vec<WorldKind>,
    /// The install effect that shows it.
    pub effect: String,
    /// Its name by client locale, `en` required; `{percent}` is the step's.
    pub name: BTreeMap<String, String>,
    /// Its description by client locale, `en` required; `{percent}` is the step's.
    pub description: BTreeMap<String, String>,
}

/// World kinds by their store names (`hub`, `cornerstone`, ...).
fn world_kinds<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<WorldKind>, D::Error> {
    let names = Vec::<String>::deserialize(deserializer)?;
    let kinds = names.iter().map(|name| name.parse::<WorldKind>());
    kinds
        .collect::<Result<_, _>>()
        .map_err(serde::de::Error::custom)
}

impl Rested {
    /// The milliseconds a full pool holds.
    #[must_use]
    pub fn full_ms(&self) -> u64 {
        self.steps.len() as u64 * self.step_ms()
    }

    /// The milliseconds of one step.
    fn step_ms(&self) -> u64 {
        (self.step_minutes * MINUTE_MS).round() as u64
    }

    /// A pool of `left_ms` after `away_ms` away: `refill_per_hour` minutes an hour more, at most
    /// full.
    #[must_use]
    pub fn refilled(&self, left_ms: u64, away_ms: i64) -> u64 {
        let away = u64::try_from(away_ms).unwrap_or(0) as f64;
        let gained = (away * self.refill_per_hour / 60.0).round() as u64;
        left_ms.saturating_add(gained).min(self.full_ms())
    }

    /// The step a pool of `left_ms` pays: the one its spent time falls in; `None` when it is spent.
    #[must_use]
    pub fn step_of(&self, left_ms: u64) -> Option<usize> {
        let left = left_ms.min(self.full_ms());
        if left == 0 {
            return None;
        }
        let spent = self.full_ms() - left;
        let step = usize::try_from(spent / self.step_ms().max(1)).ok()?;
        (step < self.steps.len()).then_some(step)
    }

    /// The Experience Gain of `step`, in percent; 0 for none.
    #[must_use]
    pub fn percent(&self, step: Option<usize>) -> f32 {
        step.and_then(|step| self.steps.get(step))
            .copied()
            .unwrap_or(0.0)
    }

    /// Whether a world of `kind` pauses it.
    #[must_use]
    pub fn paused_in(&self, kind: WorldKind) -> bool {
        self.paused.contains(&kind)
    }

    /// The sheet's modifiers for `step` while the effect giving `share` of Experience Gain shows
    /// it (module docs): one Add of `percent − 100 × share`; none for no step.
    #[must_use]
    pub fn modifiers(&self, step: Option<usize>, share: f64) -> Vec<Modifier> {
        if step.is_none() {
            return Vec::new();
        }
        let amount = f64::from(self.percent(step)) - 100.0 * share;
        vec![Modifier {
            stat: i64::try_from(EXPERIENCE_BOOST).unwrap_or_default(),
            op: op::ADD,
            amount: amount as f32,
            label: RESTED_LABEL.to_owned(),
            flags: Modifier::DEFAULT_FLAGS,
            depth_factor: 0.0,
            depth_mode: 0,
            added: 0.0,
        }]
    }

    /// The texts for `step` ([`text_keys`]): each locale's name and description, `{percent}` the
    /// step's.
    #[must_use]
    pub fn texts(&self, step: usize) -> Vec<(String, String, String)> {
        let percent = format!("{}", self.percent(Some(step)).round());
        let (name, description) = text_keys(&self.effect);
        let fill = |text: &String| text.replace("{percent}", &percent);
        let names = (self.name.iter()).map(|(locale, text)| (locale, name.clone(), fill(text)));
        let descriptions = (self.description.iter())
            .map(|(locale, text)| (locale, description.clone(), fill(text)));
        (names.chain(descriptions))
            .map(|(locale, key, text)| (locale.clone(), key, text))
            .collect()
    }

    /// The first fault of its numbers: a step not from 0 to 10,000, a step's minutes not above 0, a
    /// refill below 0, no effect, no `en` text.
    pub(crate) fn fault(&self) -> Option<&'static str> {
        let step = |step: &f32| step.is_finite() && (0.0..=10_000.0).contains(step);
        if !self.steps.iter().all(step) {
            return Some("a step is not from 0 to 10000");
        }
        if !(self.step_minutes.is_finite() && self.step_minutes > 0.0) {
            return Some("step_minutes is not above 0");
        }
        if !(self.refill_per_hour.is_finite() && self.refill_per_hour >= 0.0) {
            return Some("refill_per_hour is below 0");
        }
        if self.effect.is_empty() {
            return Some("no effect");
        }
        if !self.name.contains_key("en") || !self.description.contains_key("en") {
            return Some("no en name or description");
        }
        None
    }
}

/// The name and description keys of the effect at `path`: `$prefabs_` and its path's parts
/// joined by `_`, then `_name` and `_description` (FACT, the install's 0x110 f23 and f2 of
/// `effects/event/xmas_club_donation_buff_exp`).
#[must_use]
pub fn text_keys(path: &str) -> (String, String) {
    let stem = format!("$prefabs_{}", path.replace('/', "_"));
    (format!("{stem}_name"), format!("{stem}_description"))
}

/// The Experience Gain factor the effect at `path` adds while held: its 0x110 ExperienceBoost
/// modifiers, an Add's amount ÷ 100 and a MultiplySum's as it is, as the sheet counts them
/// (`StatSheet::experience_factor`); 0 for a path that is no such effect (FACT, the shipped one's
/// one MultiplySum of 0.015).
#[must_use]
pub fn share(prefabs: &Prefabs, path: &str) -> f64 {
    let effect = prefabs.get(path).and_then(|prefab| prefab.effect.as_ref());
    let Some(EffectDetail::Stats(stats)) = effect.map(|effect| &effect.detail) else {
        return 0.0;
    };
    let stat = i64::try_from(EXPERIENCE_BOOST).unwrap_or_default();
    let ours = stats.modifiers.iter().filter(|m| m.stat == stat);
    ours.map(|m| match m.op {
        op::ADD => f64::from(m.amount) / 100.0,
        op::MULTIPLY_SUM => f64::from(m.amount),
        _ => 0.0,
    })
    .sum()
}

impl Registry {
    /// Shows `session`'s pool of `left` on its player at `now`: the effect `path`, put on again
    /// to end with the pool, as a boost's put back (`Instance::put_on_until`), and at its
    /// respawn (`Instance::put_on_rested`); nothing for a player in no world.
    pub fn show_rested(
        &mut self,
        session: SessionId,
        path: &str,
        left: Duration,
        now: Instant,
    ) -> Vec<Outgoing> {
        let mut events = self.hide_rested(session);
        let Ok(instance) = self.located_mut(session) else {
            return events;
        };
        let Some(player) = instance.player_mut(session) else {
            return events;
        };
        player.rested = Some((path.to_owned(), now.checked_add(left).unwrap_or(now)));
        events.extend(instance.put_on_rested(session, now));
        events
    }

    /// Takes `session`'s pool off its player: its effect ended and told, and not put on at its
    /// respawn.
    pub fn hide_rested(&mut self, session: SessionId) -> Vec<Outgoing> {
        let Ok(instance) = self.located_mut(session) else {
            return Vec::new();
        };
        let Some(player) = instance.player_mut(session) else {
            return Vec::new();
        };
        let Some((path, _)) = player.rested.take() else {
            return Vec::new();
        };
        let holder = player.entity;
        let held = instance.sim.effects.on(holder);
        let ids = held
            .filter(|effect| effect.prefab == path)
            .map(|effect| effect.id);
        let ids = ids.collect();
        instance.sim.end_effects(ids, true)
    }
}

impl Instance {
    /// Puts the effect of `session`'s pool on its player at `now` while it has time left and is
    /// not held (`Registry::show_rested`): at the show and at its respawn.
    pub(crate) fn put_on_rested(&mut self, session: SessionId, now: Instant) -> Vec<Outgoing> {
        let Some(player) = self.sim.players.get(&session) else {
            return Vec::new();
        };
        let Some((path, end)) = player.rested.clone().filter(|(_, end)| *end > now) else {
            return Vec::new();
        };
        let holder = player.entity;
        let content = Arc::clone(self.content());
        let effect = content.prefabs.get(&path).and_then(|p| p.effect.as_ref());
        if effect.is_none() || self.sim.effects.on(holder).any(|e| e.prefab == path) {
            return Vec::new();
        }
        self.put_on_until(holder, &path, end, now)
    }
}

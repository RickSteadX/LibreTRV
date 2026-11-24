//! A player's subclasses: each class it owns may take another class it owns as its subclass, whose
//! stat records and power rank the player has while that class is active
//! ([`crate::stats::Source::Subclass`]; the subclass and star chart design, section 2.1).
//!
//! FACT, the 103-457 exe (`FUN_1406473e0`, `FUN_1406450a0`): the authority refuses a `SetSubclass`
//! unless the subclass is owned, is not the class itself nor its current subclass, some class is
//! at level 10 or more and 0.5 s have passed since the player's last change. Its world checks and
//! temporary classes have no counterpart in troved, and its force flag is the authority's own
//! (ours: a client's is ignored). The class is ours to check owned too: the client only sends its
//! active class.
//!
//! The subclass's passive (its class file's subclass item, on the bar at slot type 34) wears a
//! tier chooser whose tiers each ask a band of the subclass's power rank (`subclasspowerrank`) or
//! level (`subclasslevel`), so one tier holds at a time (FACT, the install; `FUN_140859800`,
//! `FUN_140859750`). The player keeps them, worked out again at each restat and at its join, and
//! the passive is worn anew when a gate of its chain comes to hold or stops holding (ours: when
//! the official server picks the tier again is UNKNOWN, docs/backlog.md).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use trove_content::tables::{Condition, prefab_key};
use trove_store::Store;

use crate::class::ClassId;
use crate::effects::in_band;
use crate::events::{Outgoing, SessionId};
use crate::registry::Registry;
use crate::stats::Restat;
use crate::{WorldContent, WorldError, progress};

/// The least time between two of a player's subclass changes (FACT, `FUN_1406473e0`: 0.5 s).
pub const SUBCLASS_CHANGE_GAP: Duration = Duration::from_millis(500);

/// The class level some class of the player must have reached before it may take a subclass (FACT,
/// `FUN_1406473e0`; the character sheet shows the slot locked until then).
pub const SUBCLASS_UNLOCK_LEVEL: u32 = 10;

/// What a subclass passive's tier gates read of its player: its subclass's power rank
/// ([`Registry::class_power_rank`]) and level (module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Standing {
    pub(crate) power_rank: i64,
    pub(crate) level: i64,
}

impl Standing {
    /// Whether `condition`, a subclass power rank or level band, holds for `standing`; never
    /// without a subclass, and `None` for any other condition.
    pub(crate) fn holds(standing: Option<Self>, condition: &Condition) -> Option<bool> {
        let (value, (low, high, mode)) = match condition {
            Condition::SubclassPowerRank { low, high, mode } => {
                (standing.map(|s| s.power_rank), (low, high, mode))
            }
            Condition::SubclassLevel { low, high, mode } => {
                (standing.map(|s| s.level), (low, high, mode))
            }
            _ => return None,
        };
        Some(value.is_some_and(|value| in_band(*mode, *low, *high, value)))
    }
}

/// The subclass gates of the chain `passive` wears: every subclass band among the requirements of
/// the prefabs it reaches, those under a `setall` or `setnone` too.
fn gates(content: &WorldContent, passive: &str) -> Vec<Condition> {
    let Some(ability) = content.abilities.get(passive) else {
        return Vec::new();
    };
    let reach = content.prefabs.reach(ability.reaches());
    let requirements = reach.prefabs.iter().filter_map(|p| p.requirements.as_ref());
    let mut conditions: Vec<&Condition> = requirements.flat_map(|r| &r.conditions).collect();
    let mut gates = Vec::new();
    while let Some(condition) = conditions.pop() {
        match condition {
            Condition::SetAll(inner) | Condition::SetNone(inner) => conditions.extend(inner),
            gate if Standing::holds(None, gate).is_some() => gates.push(gate.clone()),
            _ => {}
        }
    }
    gates
}

/// Why a subclass was refused. Messages hold class ids only.
#[derive(Debug, thiserror::Error)]
pub enum SubclassRefusal {
    /// The class or the subclass is not in the class table.
    #[error("class {0} is not in the class table")]
    UnknownClass(ClassId),
    /// The account does not own the class or the subclass.
    #[error("class {0} is not owned")]
    NotOwned(ClassId),
    /// A class cannot be its own subclass.
    #[error("a class cannot be its own subclass")]
    ItsOwn,
    /// The class has that subclass already.
    #[error("the class has that subclass already")]
    Unchanged,
    /// No class of the player has reached [`SUBCLASS_UNLOCK_LEVEL`].
    #[error("no class has reached level {SUBCLASS_UNLOCK_LEVEL}")]
    Locked,
    /// The player's last change was less than [`SUBCLASS_CHANGE_GAP`] ago.
    #[error("the last subclass change was less than 0.5 s ago")]
    TooSoon,
    /// The player is in no world, or the store failed.
    #[error(transparent)]
    World(#[from] WorldError),
}

impl Registry {
    /// The subclasses of `session`'s player's classes; `None` when it is in no world.
    #[must_use]
    pub fn subclasses(&self, session: SessionId) -> Option<&BTreeMap<ClassId, ClassId>> {
        self.player(session).map(|player| &player.subclasses)
    }

    /// Whether `session`'s player may give `class` the subclass `subclass` at `now`, as a
    /// client's `SetSubclass` asks (module docs).
    ///
    /// # Errors
    ///
    /// The [`SubclassRefusal`].
    pub fn check_subclass(
        &self,
        store: &mut Store,
        session: SessionId,
        (class, subclass): (ClassId, ClassId),
        now: Instant,
    ) -> Result<(), SubclassRefusal> {
        self.check_assignment(store, session, class, Some(subclass))?;
        let player = self
            .player(session)
            .ok_or(WorldError::UnknownSession(session))?;
        if player.subclasses.get(&class) == Some(&subclass) {
            return Err(SubclassRefusal::Unchanged);
        }
        let top = player.progress.values().map(|p| p.level).max();
        if top.unwrap_or(progress::Progress::START.level) < SUBCLASS_UNLOCK_LEVEL {
            return Err(SubclassRefusal::Locked);
        }
        let since = player
            .subclass_changed
            .map(|at| now.saturating_duration_since(at));
        if since.is_some_and(|since| since < SUBCLASS_CHANGE_GAP) {
            return Err(SubclassRefusal::TooSoon);
        }
        Ok(())
    }

    /// Gives `class` of `session`'s player the subclass `subclass` at `now` when
    /// [`Registry::check_subclass`] allows it: when `class` is the active class, its stats follow
    /// (every player of its world is told, the player its power rank when it changed).
    ///
    /// # Errors
    ///
    /// The [`SubclassRefusal`]; nothing changed then.
    pub fn set_subclass(
        &mut self,
        store: &mut Store,
        session: SessionId,
        (class, subclass): (ClassId, ClassId),
        now: Instant,
    ) -> Result<Vec<Outgoing>, SubclassRefusal> {
        self.check_subclass(store, session, (class, subclass), now)?;
        let events = self.put_subclass(session, class, Some(subclass));
        if let Some(player) = self.player_mut(session) {
            player.subclass_changed = Some(now);
        }
        Ok(events)
    }

    /// An admin's subclass of `class` for `session`'s player, `None` to clear it (troved's
    /// `subclass.set`): checked only for the classes owned and the subclass not the class itself,
    /// then applied as [`Registry::set_subclass`] applies it.
    ///
    /// # Errors
    ///
    /// The [`SubclassRefusal`]; nothing changed then.
    pub fn assign_subclass(
        &mut self,
        store: &mut Store,
        session: SessionId,
        class: ClassId,
        subclass: Option<ClassId>,
    ) -> Result<Vec<Outgoing>, SubclassRefusal> {
        self.check_assignment(store, session, class, subclass)?;
        Ok(self.put_subclass(session, class, subclass))
    }

    /// The checks of every subclass change: both classes known and owned, and the subclass not the
    /// class itself.
    fn check_assignment(
        &self,
        store: &mut Store,
        session: SessionId,
        class: ClassId,
        subclass: Option<ClassId>,
    ) -> Result<(), SubclassRefusal> {
        let account = self
            .player(session)
            .ok_or(WorldError::UnknownSession(session))?
            .account;
        for asked in std::iter::once(class).chain(subclass) {
            if !self.content().classes.contains(asked) {
                return Err(SubclassRefusal::UnknownClass(asked));
            }
            if !self.owns_class(store, account, asked)? {
                return Err(SubclassRefusal::NotOwned(asked));
            }
        }
        if subclass == Some(class) {
            return Err(SubclassRefusal::ItsOwn);
        }
        Ok(())
    }

    /// How many classes `session`'s player owns at `level` and `power_rank` or above
    /// ([`Registry::class_power_rank`]): the subclass badge's count (troved's badges).
    ///
    /// # Errors
    ///
    /// [`WorldError`] for a player in no world or a store that cannot say what it owns.
    pub fn classes_at(
        &self,
        store: &mut Store,
        session: SessionId,
        (level, power_rank): (i64, i64),
    ) -> Result<usize, WorldError> {
        let player = (self.player(session)).ok_or(WorldError::UnknownSession(session))?;
        let mut count = 0;
        for entry in self.content().classes.iter() {
            let at = player.progress.get(&entry.id).copied().unwrap_or_default();
            let rank = self.class_power_rank(session, entry.id).unwrap_or(i64::MIN);
            // The store is asked only of a class that reaches both.
            if i64::from(at.level) >= level
                && rank >= power_rank
                && self.owns_class(store, player.account, entry.id)?
            {
                count += 1;
            }
        }
        Ok(count)
    }

    /// Works out `session`'s player's [`Standing`] again and, when a gate of the passive it wears
    /// for its subclass changed whether it holds, wears that passive anew at `now` (module docs):
    /// what that tells. Nothing for a player in no world.
    pub(crate) fn follow_subclass(&mut self, session: SessionId, now: Instant) -> Vec<Outgoing> {
        let Some(player) = self.player(session) else {
            return Vec::new();
        };
        let subclass = player.subclasses.get(&player.class).copied();
        let standing = subclass.and_then(|sub| {
            let level = player.progress.get(&sub).copied().unwrap_or_default().level;
            Some(Standing {
                power_rank: self.class_power_rank(session, sub)?,
                level: i64::from(level),
            })
        });
        let was = player.subclass_standing;
        let content = Arc::clone(self.content());
        let passive = subclass
            .and_then(|sub| content.classes.get(sub))
            .and_then(|entry| content.abilities.subclass_passive(&entry.key))
            .map(prefab_key);
        let worn = |path: &str| prefab_key(path) == passive.as_deref().unwrap_or_default();
        let wears = passive.is_some() && player.worn.iter().any(|on| worn(&on.path));
        if let Some(player) = self.player_mut(session) {
            player.subclass_standing = standing;
        }
        if was == standing || !wears {
            return Vec::new();
        }
        let gates = gates(&content, passive.as_deref().unwrap_or_default());
        let held = |standing| -> Vec<Option<bool>> {
            (gates.iter())
                .map(|gate| Standing::holds(standing, gate))
                .collect()
        };
        if held(was) == held(standing) {
            return Vec::new();
        }
        self.located_mut(session)
            .map(|instance| instance.put_on_worn(session, |on| worn(&on.path), false, now))
            .unwrap_or_default()
    }

    /// Sets the subclass of `class`, restating when it is the active class.
    fn put_subclass(
        &mut self,
        session: SessionId,
        class: ClassId,
        subclass: Option<ClassId>,
    ) -> Vec<Outgoing> {
        let Some(player) = self.player_mut(session) else {
            return Vec::new();
        };
        match subclass {
            Some(subclass) => player.subclasses.insert(class, subclass),
            None => player.subclasses.remove(&class),
        };
        if player.class != class {
            return Vec::new();
        }
        let what = Restat {
            class: true,
            equipment: false,
        };
        self.restat(session, what)
    }
}

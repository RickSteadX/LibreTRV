//! An instance's effects: what the class abilities put on players, mobs and ability entities,
//! held, checked, refreshed, intercepted and ended. Only the authority adds or ends an effect
//! (FACT), so [`EffectStore`] is troved's copy of what it holds, one per instance; each effect
//! takes its id from the registry's counter ([`crate::EntityIds`]).
//!
//! A holder is a player of the instance, one of its live mobs, or an ability entity with a 0x140
//! (`Instance::add_effect_holder`). An entity's effects take no f7 and start no cooldown, their
//! mods go nowhere, and the add of one names the entity as where it came from (OBSERVED).
//!
//! `apply` takes one prefab to one holder in this order. The holder's intercepts (0x1B4) may catch
//! it and apply another in its place. CanApply refuses a unique effect already held, a holder that
//! carries one of its immunity tags, and a running cooldown of its path. A 0x5C applies its list
//! and a 0x11A asks for a spawn ([`Application::spawns`]); neither is held. A copy of the same
//! prefab from the same caster is refreshed. Otherwise the effect is added, in map f0 for a hit's
//! f16 and in f1 with `TRANSIENT` for an applier's (INFERRED). An item's own cast, a 0x10E with
//! f20 false, refreshes a copy with the source 0 whatever item cast it (ours), so a client's item
//! ids cannot stack copies. [`Application`] says what became of each prefab the apply reached, and
//! `MAX_DEPTH` and `MAX_STEPS` stop content that loops.
//!
//! A holder's tags are its own prefab's plus those of the effects it holds (INFERRED: a stun's
//! `no attack` reads as its holder's), so a mob's [`crate::MobSeed::tags`] can keep an effect off
//! it. Of a 0x1B4's flags, s1.f3 is taken as same-source and f10 as self-removal (INFERRED). Not
//! checked: the requirements 0x1DE, f3's world flag, which no troved world sets, and a mob's
//! cooldowns, which it does not hold.
//!
//! An effect lasts f4 × f25 seconds, × f7 on a player, and a negative one never ends. It ends at
//! the instance's first tick past its end. A stat effect (0x110, 0x106) puts its mods on a player's
//! [`crate::stats::StatSheet`] or a mob's sheet ([`crate::mobs::sheet`]). The stun, the damage over
//! time and the shield have their own files; a refresh leaves a kind's state as it was. Any other
//! kind is held and does nothing more.
//!
//! Every player of the instance is told of an add, a refresh and a removal, except for the
//! server-only kinds (`SERVER_ONLY`), and a player who comes later is shown what is held. A mob's
//! death or a holder's removal drops its effects silently. A player's death ends all its effects
//! with their removals at the next tick, a leave drops them with the player, and a class switch
//! ends those of its old bar's items. Times are on the instance's clock until troved encodes them.
//!
//! Research, "the note" below: docs/research/abilities-icemage.md, section 3.6.
//!
//! No effect's values, nor any player's health, energy or stats, go to a log.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use tracing::{debug, trace};
use trove_content::tables::{EffectBase, EffectDetail, EffectPrefab, StatEffect, prefab_key};

use crate::content::WorldContent;
use crate::events::{EntityId, EntityIds, Outgoing, SessionId, WorldEvent};
use crate::instance::{Health, Instance, Player};
use crate::mobs::Mob;
use crate::mobs::sheet::{MobModifier, MobSheet};
use crate::stats::{Source, StatSheet};

/// The intercept's modes that catch an effect (FACT `FUN_1406e6a70`).
pub(crate) const INTERCEPTING_MODES: [i64; 3] = [0, 1, 5];

/// The intercept's mode that blocks the effect it catches (FACT `FUN_1406e6a70`).
pub(crate) const BLOCKING_MODE: i64 = 1;

/// The tag of an effect no intercept catches (FACT `FUN_1406e6a70`; compared without case, ours).
pub(crate) const NOT_INTERCEPTABLE: &str = "NotInterceptable";

/// The tag an applier adds to the effects it builds, 0xD4 f1 (FACT `FUN_1406c2460`; OBSERVED on
/// the iceshards stun and snare and on `freezeblast_effect_damage`, section 3.6).
pub(crate) const TRANSIENT: &str = "transient";

/// The kinds the players are never told of: the intercept, the apply-effects and the
/// spawn-prefabs effects (OBSERVED: none of their paths in hub-world, against 20 iceshards stuns
/// and 23 snares, section 3.6; INFERRED: instant and bookkeeping effects never reach the wire).
pub(crate) const SERVER_ONLY: [u64; 3] = [0x1B4, 0x5C, 0x11A];

/// The team, 0x0C f1, of a player's effects (OBSERVED: 1 in every add of the ice mage's effects
/// with a 0x0C, section 3.6), and of anything cast that is not a mob (ours).
pub(crate) const PLAYER_TEAM: i64 = 1;

/// The team of a mob's effects (OBSERVED: 2 in a mob affix's `damage_shield`, section 4.4, and in
/// all 31 mob bullets of S1).
pub(crate) const MOB_TEAM: i64 = 2;

/// How deep one apply goes through intercepts and 0x5C lists before it stops (ours: an apply of
/// the ice mage's goes one deep at most, to an intercept's prefab or a 0x5C's list).
pub(crate) const MAX_DEPTH: u8 = 8;

/// How many prefabs one apply reaches before it stops (ours: a 0x5C that lists itself, or an
/// intercept that applies what it catches, would otherwise multiply at every depth; an apply of
/// the ice mage's reaches 5 at most).
pub(crate) const MAX_STEPS: usize = 64;

/// One of the holder's effect maps, 0x102 f0 and f1 (the note's section 3.6; f2's use is
/// UNKNOWN and nothing here puts an effect there).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EffectMap {
    /// Field 0: what a hit's f16 applied (INFERRED; OBSERVED `icicledrop_effect_snare` and
    /// `freezeblast_effect_stun`).
    F0,
    /// Field 1: what an applier, 0x5C or 0x10E, built (INFERRED; OBSERVED the iceshards stun and
    /// snare, `freezeblast_effect_damage`, `iceward_effect_shield`).
    F1,
}

/// How an effect comes to its holder (`apply`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Via {
    /// A hit's `DamageParameters` f16 (FACT `FUN_1406c21c0`): map f0 (INFERRED, 6 of 6 golden
    /// cases, the note's section 3.6), no `TRANSIENT` tag.
    Hit,
    /// An applier, 0x5C or 0x10E, which builds the effect through `FUN_1406c2460` (FACT) and so
    /// adds `TRANSIENT` (FACT): map f1 (INFERRED, the same 6 cases).
    Applier,
}

impl Via {
    /// The map the effect lands in.
    #[must_use]
    pub fn map(self) -> EffectMap {
        match self {
            Self::Hit => EffectMap::F0,
            Self::Applier => EffectMap::F1,
        }
    }
}

/// The state a kind's own rules keep on a held effect, set at its add (docs/abilities-plan.md
/// step 5; the module docs).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KindState {
    /// A damage over time's (0x138) next tick, on the instance's clock: the wire's s1.f7 (OBSERVED
    /// the start + 0.5, the note's section 4.3), on the grid of its s1.f5 from its start; `None`
    /// for any other kind, and once its caster is missing.
    pub next_tick: Option<Instant>,
    /// Whether a stun (0x1E4) holds its holder: every stun, from its add to its end.
    pub stunned: bool,
    /// A shield's (0x106 s2) hits counted so far, while it is registered with its holder: from
    /// its add to its end; `None` for any other kind.
    pub shield_hits: Option<u32>,
}

/// One held effect (module docs).
#[derive(Clone, Debug, PartialEq)]
pub struct Effect {
    /// Its id, the registry's counter's.
    pub id: EntityId,
    /// Its prefab ([`prefab_key`]).
    pub prefab: String,
    /// The wire id of its effect component (0x110, 0x1E4, ...).
    pub component: u64,
    /// The entity that holds it.
    pub holder: EntityId,
    /// The entity that cast it, 0x0C f0.
    pub caster: EntityId,
    /// What its section 0 f1 carries, as the caller gave it: the ability item, a hit's server-side
    /// source (a bullet's id + 1, OBSERVED 41 of 41), −1, or nothing (the note's sections 3.6 and
    /// 4.3).
    pub source: Option<i64>,
    /// The map it is in.
    pub map: EffectMap,
    /// Whether an applier added `TRANSIENT` to its 0xD4.
    pub transient: bool,
    /// Its tags: its prefab's 0xD4, with `TRANSIENT` when an applier added it.
    pub tags: Vec<String>,
    /// When it started, or was last refreshed, on the instance's clock.
    pub start: Instant,
    /// When it ends; `None` for one that never does.
    pub end: Option<Instant>,
    /// Its kind's state.
    pub state: KindState,
}

/// Why an effect was not applied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The content holds no effect of that path.
    Unknown,
    /// No live player, live mob or effect holder of the instance has that entity id (module docs).
    NoHolder,
    /// It is unique (f10) and the holder holds it.
    Unique,
    /// The holder carries this one of its immunity tags (f11).
    Immune(String),
    /// The holder's cooldown for its path runs.
    Cooldown,
    /// The apply went deeper than `MAX_DEPTH`, or had reached `MAX_STEPS` prefabs.
    TooDeep,
}

/// What became of one prefab an apply reached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// It is held under this id.
    Added(EntityId),
    /// The held copy of this id was refreshed.
    Refreshed(EntityId),
    /// It was not applied.
    Refused(Refusal),
    /// The intercept `by` caught it and applied `into` in its place (none for an empty entry);
    /// `blocked` when the intercept's mode stopped the original there.
    Intercepted {
        /// The intercept.
        by: EntityId,
        /// What it applied instead.
        into: Option<String>,
        /// Whether the original stopped there.
        blocked: bool,
    },
    /// A 0x5C applied its list (the steps after it).
    Ran,
    /// A 0x11A asked for its spawn ([`Application::spawns`]).
    Spawn,
}

/// One prefab an apply reached and what became of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    /// The prefab ([`prefab_key`]).
    pub prefab: String,
    /// 0 for the prefab asked for, one more for each intercept or 0x5C list it went through.
    pub depth: u8,
    /// What became of it.
    pub outcome: Outcome,
}

/// A spawn a 0x11A asked for, which `Instance::run_spawns` makes ([`crate::ability_entities`]): its
/// prefabs at the holder, the caster's.
#[derive(Clone, Debug, PartialEq)]
pub struct SpawnRequest {
    /// The 0x11A effect's prefab.
    pub prefab: String,
    /// Where: its holder.
    pub holder: EntityId,
    /// Whose.
    pub caster: EntityId,
    /// The source the apply carried, kept for the record: no spawn reads it (ours; whether the
    /// exe's 0x11A hands it on is UNKNOWN).
    pub source: Option<i64>,
}

/// What one `apply` did (module docs).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Application {
    /// Each prefab it reached, in order: the one asked for, then what an intercept applied in its
    /// place or a 0x5C's list, depth first; an intercepted effect of mode 0 or 5 shows twice, its
    /// interception and then its own outcome.
    pub steps: Vec<Step>,
    /// The spawns the 0x11A among them asked for.
    pub spawns: Vec<SpawnRequest>,
    /// What the players are told.
    pub events: Vec<Outgoing>,
}

impl Application {
    /// What became of the prefab asked for: its last step at depth 0.
    #[must_use]
    pub fn outcome(&self) -> Option<&Outcome> {
        self.steps
            .iter()
            .rev()
            .find(|step| step.depth == 0)
            .map(|step| &step.outcome)
    }
}

/// An instance's effects (module docs).
#[derive(Clone, Debug, Default)]
pub struct EffectStore {
    effects: BTreeMap<EntityId, Effect>,
    /// The entities beside players and mobs that hold effects (module docs).
    holders: BTreeSet<EntityId>,
    /// The damage over time's hits waiting to land: start hits from adds, end hits from ends,
    /// which the instance lands where it has its whole self (step 5, `dot`).
    hits: Vec<dot::EffectHit>,
    /// The own prefab tags of those holders that have any (module docs; step 6).
    holder_tags: BTreeMap<EntityId, Vec<String>>,
}

impl EffectStore {
    /// An empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Every held effect, in id order.
    pub fn iter(&self) -> impl Iterator<Item = &Effect> {
        self.effects.values()
    }

    /// The effects `holder` holds, in id order.
    pub fn on(&self, holder: EntityId) -> impl Iterator<Item = &Effect> {
        self.effects
            .values()
            .filter(move |effect| effect.holder == holder)
    }

    /// The effect of id `id`.
    #[must_use]
    pub fn get(&self, id: EntityId) -> Option<&Effect> {
        self.effects.get(&id)
    }

    /// How many effects it holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.effects.len()
    }

    /// Whether it holds none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.effects.is_empty()
    }

    /// Whether `entity` is one of the holders beside players and mobs (module docs).
    #[must_use]
    pub fn is_holder(&self, entity: EntityId) -> bool {
        self.holders.contains(&entity)
    }
}

/// The parts of an instance the effects change, borrowed apart ([`Instance::effect_parts`]).
pub(crate) struct Parts<'a> {
    pub(crate) store: &'a mut EffectStore,
    pub(crate) players: &'a mut BTreeMap<SessionId, Player>,
    pub(crate) mobs: &'a mut Vec<Mob>,
    pub(crate) content: &'a WorldContent,
    pub(crate) ids: &'a EntityIds,
}

/// The parts of an instance the effects read ([`Instance::effect_view`]).
pub(crate) struct View<'a> {
    pub(crate) store: &'a EffectStore,
    pub(crate) players: &'a BTreeMap<SessionId, Player>,
    pub(crate) mobs: &'a [Mob],
    pub(crate) content: &'a WorldContent,
}

/// Where a holder is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Held {
    /// The player of this session.
    Player(SessionId),
    /// The mob at this index.
    Mob(usize),
    /// An entity of the store's holders (module docs).
    Entity,
}

/// Where the entity `holder` is among `players`, `mobs` and the holders of `store`, dead or alive.
fn find(
    store: &EffectStore,
    players: &BTreeMap<SessionId, Player>,
    mobs: &[Mob],
    holder: EntityId,
) -> Option<Held> {
    if let Some((&session, _)) = players.iter().find(|(_, player)| player.entity == holder) {
        return Some(Held::Player(session));
    }
    if let Some(index) = mobs.iter().position(|mob| mob.view.entity == holder) {
        return Some(Held::Mob(index));
    }
    store.is_holder(holder).then_some(Held::Entity)
}

/// Where the live holder `holder` is: a player not dead, a mob not dead, an entity of the store's
/// holders.
fn live(
    store: &EffectStore,
    players: &BTreeMap<SessionId, Player>,
    mobs: &[Mob],
    holder: EntityId,
) -> Option<Held> {
    find(store, players, mobs, holder).filter(|held| match *held {
        Held::Player(session) => players
            .get(&session)
            .is_some_and(|player| player.death.is_none()),
        Held::Mob(index) => mobs.get(index).is_some_and(|mob| !mob.brain.dead()),
        Held::Entity => true,
    })
}

/// Whether `tags` hold `tag`, compared without case (ours).
fn has_tag(tags: &[String], tag: &str) -> bool {
    tags.iter().any(|held| held.eq_ignore_ascii_case(tag))
}

/// When an effect of `base` started at `start` ends on a holder that is a player or not (module
/// docs); `None` for never.
fn end_of(base: &EffectBase, on_player: bool, start: Instant) -> Option<Instant> {
    let mut seconds = f64::from(base.duration) * f64::from(base.factor);
    if on_player {
        seconds *= f64::from(base.player_factor);
    }
    if !(seconds.is_finite() && seconds >= 0.0) {
        return None;
    }
    Duration::try_from_secs_f64(seconds)
        .ok()
        .and_then(|duration| start.checked_add(duration))
}

/// The team of `caster`: [`MOB_TEAM`] for one of `mobs`, else [`PLAYER_TEAM`].
pub(crate) fn team_of(mobs: &[Mob], caster: EntityId) -> i64 {
    if mobs.iter().any(|mob| mob.view.entity == caster) {
        MOB_TEAM
    } else {
        PLAYER_TEAM
    }
}

/// The stat mods of an effect prefab's kind, 0x110's or 0x106's.
fn stat_effect(prefab: &EffectPrefab) -> Option<&StatEffect> {
    match &prefab.effect.as_ref()?.detail {
        EffectDetail::Stats(stats) | EffectDetail::Shield { stats, .. } => Some(stats),
        _ => None,
    }
}

/// The source, f4, of the mods `stats` of the effect `effect` on `holder`: the holder when s1.f9
/// says so, else the effect (FACT `FUN_1408f1fe0`; OBSERVED, the note's section 3.6).
fn mods_source(stats: &StatEffect, holder: EntityId, effect: EntityId) -> EntityId {
    if stats.holder_is_source {
        holder
    } else {
        effect
    }
}

/// The own prefab tags of the holder at `held` (module docs): a mob's ([`crate::MobSeed::tags`]),
/// an ability entity's as it was made a holder with them, none for a player.
fn own_tags<'a>(
    store: &'a EffectStore,
    mobs: &'a [Mob],
    holder: EntityId,
    held: Held,
) -> &'a [String] {
    match held {
        Held::Mob(index) => mobs.get(index).map_or(&[], |mob| mob.tags.as_slice()),
        Held::Entity => store.holder_tags.get(&holder).map_or(&[], Vec::as_slice),
        Held::Player(_) => &[],
    }
}

/// CanApply of the effect `prefab` (at `key`) on the holder at `held` (module docs).
fn check(
    store: &EffectStore,
    players: &BTreeMap<SessionId, Player>,
    mobs: &[Mob],
    holder: EntityId,
    held: Held,
    key: &str,
    prefab: &EffectPrefab,
) -> Result<(), Refusal> {
    let Some(effect) = &prefab.effect else {
        return Err(Refusal::Unknown);
    };
    if effect.base.unique && store.on(holder).any(|other| other.prefab == key) {
        return Err(Refusal::Unique);
    }
    // The holder's tags are its own prefab's (FACT `FUN_1407a2200`) and its effects' (INFERRED,
    // ours: module docs).
    let own = own_tags(store, mobs, holder, held);
    if let Some(tag) = effect.base.immunity.iter().find(|tag| {
        has_tag(own, tag.as_str())
            || store
                .on(holder)
                .any(|other| has_tag(&other.tags, tag.as_str()))
    }) {
        return Err(Refusal::Immune(tag.clone()));
    }
    // A cooldown that runs: its time remaining (INFERRED for `FUN_14065c660`, module docs).
    if let Held::Player(session) = held
        && players
            .get(&session)
            .is_some_and(|player| player.cooldowns().remaining(key) > 0.0)
    {
        return Err(Refusal::Cooldown);
    }
    Ok(())
}

/// Whether the effect `prefab` would pass CanApply on `holder`, a live holder of the instance
/// (module docs): its uniqueness, its immunity tags against the holder's, the holder's cooldown
/// for its path. Its intercepts are not asked, nor is a refresh: the client's 0x10E asks CanApply
/// alone of each of its f2 effects on the caster (FACT `FUN_140742080`), as step 3's check does.
/// The caster takes no part in CanApply's checks (FACT, the note's section 3.6); it is taken for
/// the requirements component 0x1DE, which is not read (UNKNOWN). `false` for a prefab the content
/// does not hold as an effect, or a holder that is not a live one of the instance.
pub(crate) fn can_apply(
    instance: &Instance,
    holder: EntityId,
    _caster: EntityId,
    prefab: &str,
) -> bool {
    let view = instance.effect_view();
    let key = prefab_key(prefab);
    let Some(found) = view.content.effects.get(&key) else {
        return false;
    };
    live(view.store, view.players, view.mobs, holder).is_some_and(|held| {
        check(
            view.store,
            view.players,
            view.mobs,
            holder,
            held,
            &key,
            found,
        )
        .is_ok()
    })
}

/// Applies the effect `prefab` to `holder`, cast by `caster` with the source `source` (section 0
/// f1, as the caller has it), as `via` says, at `now` (module docs): what became of it and of what
/// it led to, and what the players are told, the start hits of the damage over time it added and
/// what those led to among it: their events and their f16's spawns, not their f16's steps.
pub(crate) fn apply(
    instance: &mut Instance,
    holder: EntityId,
    caster: EntityId,
    source: Option<i64>,
    prefab: &str,
    via: Via,
    now: Instant,
) -> Application {
    let mut application = Application::default();
    let ask = Ask {
        holder,
        caster,
        source,
        item_cast: false,
    };
    instance
        .effect_parts()
        .apply(ask, prefab, via, now, 0, &mut application);
    // Step 5: the start hits of the damage over time it added land at once, with what they lead
    // to: their events, and the spawns their f16 asks for.
    let landed = instance.land_effect_hits(now);
    application.events.extend(landed.events);
    application.spawns.extend(landed.spawns);
    application
}

/// Who an apply is for: its holder, its caster and its source, which every step it reaches keeps,
/// and whether it is an item's own cast ([`apply_item_cast`]).
#[derive(Clone, Copy, Debug)]
struct Ask {
    holder: EntityId,
    caster: EntityId,
    source: Option<i64>,
    /// A copy held with the same source is refreshed whatever its caster (module docs).
    item_cast: bool,
}

impl Parts<'_> {
    /// The sessions told of a change: every player present.
    fn told(&self) -> Vec<SessionId> {
        self.players.keys().copied().collect()
    }

    /// `event` to every player present.
    fn tell(&self, event: &WorldEvent, events: &mut Vec<Outgoing>) {
        events.extend(
            self.told()
                .into_iter()
                .map(|to| Outgoing::new(to, event.clone())),
        );
    }

    /// One apply's step (module docs), recursing through intercepts and 0x5C lists.
    fn apply(
        &mut self,
        ask: Ask,
        prefab: &str,
        via: Via,
        now: Instant,
        depth: u8,
        out: &mut Application,
    ) {
        let key = prefab_key(prefab);
        let step = |outcome| Step {
            prefab: key.clone(),
            depth,
            outcome,
        };
        if depth > MAX_DEPTH || out.steps.len() >= MAX_STEPS {
            out.steps.push(step(Outcome::Refused(Refusal::TooDeep)));
            return;
        }
        let content = self.content;
        let Some(found) = content
            .effects
            .get(&key)
            .filter(|found| found.effect.is_some())
        else {
            out.steps.push(step(Outcome::Refused(Refusal::Unknown)));
            return;
        };
        let Some(held) = live(self.store, self.players, self.mobs, ask.holder) else {
            out.steps.push(step(Outcome::Refused(Refusal::NoHolder)));
            return;
        };
        if !has_tag(&found.tags, NOT_INTERCEPTABLE)
            && self.intercept(ask, &key, via, now, depth, out)
        {
            return;
        }
        if let Err(refusal) = check(
            self.store,
            self.players,
            self.mobs,
            ask.holder,
            held,
            &key,
            found,
        ) {
            trace!(holder = %ask.holder, prefab = %key, ?refusal, "an effect refused");
            out.steps.push(step(Outcome::Refused(refusal)));
            return;
        }
        let Some(effect) = &found.effect else {
            return;
        };
        match &effect.detail {
            EffectDetail::Apply(list) => {
                if !list.field_7.is_empty() {
                    debug!(prefab = %key, "a 0x5C's second list (s1.f7) is not run");
                }
                out.steps.push(step(Outcome::Ran));
                for next in &list.effects {
                    self.apply(ask, next, Via::Applier, now, depth + 1, out);
                }
                return;
            }
            EffectDetail::Spawn(_) => {
                out.steps.push(step(Outcome::Spawn));
                out.spawns.push(SpawnRequest {
                    prefab: key.clone(),
                    holder: ask.holder,
                    caster: ask.caster,
                    source: ask.source,
                });
                return;
            }
            _ => {}
        }
        let held_copy = self
            .store
            .on(ask.holder)
            .find(|other| {
                other.prefab == key
                    && (other.caster == ask.caster || (ask.item_cast && other.source == ask.source))
            })
            .map(|other| other.id);
        if let Some(id) = held_copy {
            self.refresh(id, ask.source, &effect.base, held, now, &mut out.events);
            out.steps.push(step(Outcome::Refreshed(id)));
            return;
        }
        let id = self.add(ask, &key, found, held, via, now, &mut out.events);
        out.steps.push(step(Outcome::Added(id)));
    }

    /// The holder's intercepts on the effect at `key` (module docs): whether one blocked it.
    fn intercept(
        &mut self,
        ask: Ask,
        key: &str,
        via: Via,
        now: Instant,
        depth: u8,
        out: &mut Application,
    ) -> bool {
        let content = self.content;
        let catching: Vec<(EntityId, bool, String, bool)> =
            self.store
                .on(ask.holder)
                .filter_map(|held| {
                    let EffectDetail::Intercept(intercept) =
                        &content.effects.get(&held.prefab)?.effect.as_ref()?.detail
                    else {
                        return None;
                    };
                    if !INTERCEPTING_MODES.contains(&intercept.mode)
                        || (intercept.field_3 && held.caster != ask.caster)
                    {
                        return None;
                    }
                    let entry = intercept.entries.iter().find(|entry| {
                        entry.intercepts.iter().any(|path| prefab_key(path) == key)
                    })?;
                    Some((
                        held.id,
                        intercept.mode == BLOCKING_MODE,
                        entry.into.clone(),
                        intercept.field_10,
                    ))
                })
                .collect();
        for (by, blocked, into, removes) in catching {
            if self.store.get(by).is_none() {
                continue;
            }
            let into = (!into.is_empty()).then_some(into);
            trace!(holder = %ask.holder, prefab = %key, intercept = %by, blocked, "an effect intercepted");
            out.steps.push(Step {
                prefab: key.to_owned(),
                depth,
                outcome: Outcome::Intercepted {
                    by,
                    into: into.clone(),
                    blocked,
                },
            });
            if removes {
                self.end(by, true, &mut out.events);
            }
            if let Some(into) = into {
                self.apply(ask, &into, via, now, depth + 1, out);
            }
            if blocked {
                return true;
            }
        }
        false
    }

    /// Refreshes the held effect `id` at `now` with `source` (module docs).
    fn refresh(
        &mut self,
        id: EntityId,
        source: Option<i64>,
        base: &EffectBase,
        held: Held,
        now: Instant,
        events: &mut Vec<Outgoing>,
    ) {
        let Some(effect) = self.store.effects.get_mut(&id) else {
            return;
        };
        effect.start = now;
        effect.end = end_of(base, matches!(held, Held::Player(_)), now);
        // Patched only where its add carried one.
        let patched = effect.source.and(source);
        if patched.is_some() {
            effect.source = patched;
        }
        debug!(holder = %effect.holder, effect = %id, prefab = %effect.prefab, "effect refreshed");
        if SERVER_ONLY.contains(&effect.component) {
            return;
        }
        let event = WorldEvent::EffectRefreshed {
            holder: effect.holder,
            effect: id,
            map: effect.map,
            component: effect.component,
            index: effect.component / 2,
            source: patched,
            start: now,
        };
        self.tell(&event, events);
    }

    /// Adds the effect `found` (at `key`) to the holder at `held` (module docs): its id.
    #[allow(clippy::too_many_arguments)]
    fn add(
        &mut self,
        ask: Ask,
        key: &str,
        found: &EffectPrefab,
        held: Held,
        via: Via,
        now: Instant,
        events: &mut Vec<Outgoing>,
    ) -> EntityId {
        let id = self.ids.next();
        let Some(component) = &found.effect else {
            return id;
        };
        let transient = via == Via::Applier && !has_tag(&found.tags, TRANSIENT);
        let mut tags = found.tags.clone();
        if transient {
            tags.push(TRANSIENT.to_owned());
        }
        let effect = Effect {
            id,
            prefab: key.to_owned(),
            component: component.component,
            holder: ask.holder,
            caster: ask.caster,
            source: ask.source,
            map: via.map(),
            transient,
            tags,
            start: now,
            end: end_of(&component.base, matches!(held, Held::Player(_)), now),
            state: KindState::starting(&component.detail, now),
        };
        debug!(holder = %ask.holder, effect = %id, prefab = %key, "effect added");
        if !SERVER_ONLY.contains(&effect.component) {
            let event = WorldEvent::EffectAdded {
                holder: ask.holder,
                effect: id,
                map: effect.map,
                prefab: effect.prefab.clone(),
                component: effect.component,
                source: effect.source,
                caster: ask.caster,
                team: team_of(self.mobs, ask.caster),
                start: now,
                transient,
                next_tick: effect.state.next_tick,
                // An ability entity holds effects from its birth alone (crate::ability_entities),
                // whose f2 is the holder; any other's is the caster.
                from: if held == Held::Entity {
                    ask.holder
                } else {
                    ask.caster
                },
            };
            self.tell(&event, events);
        }
        self.store.effects.insert(id, effect);
        if let Some(stats) = stat_effect(found) {
            let source = mods_source(stats, ask.holder, id);
            self.put_mods(id, held, source, stats, events);
        }
        // Step 5: a stun's, a damage over time's start.
        self.kind_started(id, held, now, events);
        id
    }

    /// Puts the mods `stats` of the effect `id`, their source `source`, on the holder at `held`.
    fn put_mods(
        &mut self,
        id: EntityId,
        held: Held,
        source: EntityId,
        stats: &StatEffect,
        events: &mut Vec<Outgoing>,
    ) {
        match held {
            Held::Player(session) => {
                let Some(player) = self.players.get_mut(&session) else {
                    return;
                };
                let change = player
                    .stats
                    .set(Source::Effect(id.0), stats.modifiers.clone());
                follow_max_health(&player.stats, &mut player.health);
                if !change.is_empty() {
                    let event = WorldEvent::EffectStatsChanged {
                        player: player.entity,
                        effect: id,
                        source,
                        change,
                    };
                    self.tell(&event, events);
                }
            }
            Held::Mob(index) => {
                let Some(mob) = self.mobs.get_mut(index) else {
                    return;
                };
                let entries = stats
                    .modifiers
                    .iter()
                    .map(|modifier| MobModifier {
                        modifier: modifier.clone(),
                        // The id's eight bytes as they are.
                        source: source.0 as i64,
                    })
                    .collect();
                let change = mob.sheet.set_effect(id, entries);
                mob.brain.set_speed_factor(mob.sheet.movement_factor());
                if !change.is_empty() {
                    let event = WorldEvent::MobSheetChanged {
                        mob: mob.view.entity,
                        change,
                    };
                    self.tell(&event, events);
                }
            }
            // An ability entity keeps no sheet here (module docs).
            Held::Entity => {}
        }
    }

    /// Ends the effect `id`: its removal and its mods' when `told`, else silently (module docs).
    fn end(&mut self, id: EntityId, told: bool, events: &mut Vec<Outgoing>) {
        let Some(effect) = self.store.effects.remove(&id) else {
            return;
        };
        debug!(holder = %effect.holder, effect = %id, prefab = %effect.prefab, told, "effect ended");
        if told && !SERVER_ONLY.contains(&effect.component) {
            let event = WorldEvent::EffectRemoved {
                holder: effect.holder,
                effect: id,
                map: effect.map,
            };
            self.tell(&event, events);
        }
        // Step 5: a stun's, a damage over time's end.
        self.kind_ended(&effect, told, events);
        match find(self.store, self.players, self.mobs, effect.holder) {
            Some(Held::Player(session)) => {
                let Some(player) = self.players.get_mut(&session) else {
                    return;
                };
                let change = player.stats.set(Source::Effect(id.0), Vec::new());
                follow_max_health(&player.stats, &mut player.health);
                if told && !change.is_empty() {
                    let source = self
                        .content
                        .effects
                        .get(&effect.prefab)
                        .and_then(stat_effect)
                        .map_or(id, |stats| mods_source(stats, effect.holder, id));
                    let event = WorldEvent::EffectStatsChanged {
                        player: player.entity,
                        effect: id,
                        source,
                        change,
                    };
                    self.tell(&event, events);
                }
            }
            Some(Held::Mob(index)) => {
                let Some(mob) = self.mobs.get_mut(index) else {
                    return;
                };
                let change = mob.sheet.set_effect(id, Vec::new());
                mob.brain.set_speed_factor(mob.sheet.movement_factor());
                if told && !change.is_empty() {
                    let event = WorldEvent::MobSheetChanged {
                        mob: mob.view.entity,
                        change,
                    };
                    self.tell(&event, events);
                }
            }
            Some(Held::Entity) | None => {}
        }
    }

    /// Ends each of `ids`, told or not.
    fn end_all(&mut self, ids: Vec<EntityId>, told: bool) -> Vec<Outgoing> {
        let mut events = Vec::new();
        for id in ids {
            self.end(id, told, &mut events);
        }
        events
    }
}

/// `health`'s maximum follows stat 2 of `stats`, its current health within it, as a restat leaves
/// them ([`crate::stats`]).
fn follow_max_health(stats: &StatSheet, health: &mut Health) {
    let max = stats.max_health();
    if max.is_finite() && max > 0.0 {
        health.max = max;
        health.now = health.now.min(max);
    }
}

/// `stats` without any effect's mods ([`crate::stats::Source::Effect`]), and `health` within the
/// maximum they then give when they held any: a player takes its stats and health to its next
/// world without the effects it left behind (module docs).
pub(crate) fn without_effects(mut stats: StatSheet, mut health: Health) -> (StatSheet, Health) {
    if !stats.clear_effects().is_empty() {
        follow_max_health(&stats, &mut health);
    }
    (stats, health)
}

impl Instance {
    /// The effects the instance holds.
    #[must_use]
    pub fn effects(&self) -> &EffectStore {
        self.effect_view().store
    }

    /// The modifier sheet of the mob `mob` ([`crate::mobs::sheet`]); `None` for one the instance
    /// does not keep.
    #[must_use]
    pub fn mob_sheet(&self, mob: EntityId) -> Option<&MobSheet> {
        self.effect_view()
            .mobs
            .iter()
            .find(|candidate| candidate.view.entity == mob)
            .map(|found| &found.sheet)
    }

    /// The effects' part of the tick at `now` (module docs): the effects of a dead mob or of a
    /// holder that is gone go silently, a dead player's end with their removals, then each effect
    /// whose end `now` is past ends with its removal, in id order, a damage over time's owed ticks
    /// queued first.
    pub(crate) fn tick_effects(&mut self, now: Instant) -> Vec<Outgoing> {
        let mut parts = self.effect_parts();
        if parts.store.is_empty() {
            return Vec::new();
        }
        let mut silent = Vec::new();
        let mut dead = Vec::new();
        let mut due = Vec::new();
        for effect in parts.store.iter() {
            match find(parts.store, parts.players, parts.mobs, effect.holder) {
                None => silent.push(effect.id),
                Some(Held::Mob(index)) if parts.mobs[index].brain.dead() => silent.push(effect.id),
                Some(Held::Player(session))
                    if parts
                        .players
                        .get(&session)
                        .is_some_and(|player| player.death.is_some()) =>
                {
                    dead.push(effect.id);
                }
                Some(_) if effect.end.is_some_and(|end| now > end) => due.push(effect.id),
                Some(_) => {}
            }
        }
        let mut events = parts.end_all(silent, false);
        events.extend(parts.end_all(dead, true));
        // Step 5: a damage over time that expires gives the ticks it still owes before its end
        // hit.
        parts.owe_ticks(&due, now);
        events.extend(parts.end_all(due, true));
        events
    }

    /// Drops the effects `holder` holds, telling nothing: its leave, its world change, its logout
    /// (module docs).
    pub(crate) fn drop_effects_of(&mut self, holder: EntityId) {
        let mut parts = self.effect_parts();
        let held: Vec<EntityId> = parts.store.on(holder).map(|effect| effect.id).collect();
        parts.end_all(held, false);
    }

    /// Ends, with their removals, the effects `holder` holds that come from one of `items`
    /// ([`from_item`]): a class switch's, for the items of the bar it leaves (module docs;
    /// `Instance::leave_class` calls it).
    pub(crate) fn end_item_effects(&mut self, holder: EntityId, items: &[i64]) -> Vec<Outgoing> {
        let mut parts = self.effect_parts();
        let held: Vec<EntityId> = parts
            .store
            .on(holder)
            .filter(|effect| items.iter().any(|&item| from_item(effect, item)))
            .map(|effect| effect.id)
            .collect();
        parts.end_all(held, true)
    }

    /// Lets `entity`, which is neither a player nor a mob of the instance, hold effects from now on
    /// (module docs), with `tags` its own prefab's tags (0xD4), which CanApply checks an
    /// effect's immunity tags against (module docs): an ability entity at its birth, before the
    /// effects it applies to itself ([`crate::ability_entities`]).
    pub(crate) fn add_effect_holder(&mut self, entity: EntityId, tags: Vec<String>) {
        let store = self.effect_parts().store;
        store.holders.insert(entity);
        if !tags.is_empty() {
            store.holder_tags.insert(entity, tags);
        }
    }

    /// `entity` holds effects no more, and those it held go, telling nothing (module docs): an
    /// ability entity's removal ([`crate::ability_entities`]).
    pub(crate) fn remove_effect_holder(&mut self, entity: EntityId) {
        self.effect_parts().store.holders.remove(&entity);
        self.effect_parts().store.holder_tags.remove(&entity);
        self.drop_effects_of(entity);
    }
}

// The follow-ups of docs/abilities-plan.md steps 3 and 4: the stun's check of a begin, which
// effects come from an ability item, an item's own cast, and what a player who comes later is
// shown of the effects held ([`show`]).

/// Whether `holder` holds a stun, an effect whose kind is 0x1E4 (module docs): a stunned player's
/// begins are refused while it holds it, and its running ability is left alone (FACT, the note's
/// section 4.1: the stun ORs 4 into the combat input's +0xf4, which `FUN_1407641a0` and
/// `FUN_140763d50` check before a begin; [`crate::abilities`]). It holds the stun until the tick
/// that ends it, as [`KindState::stunned`] says.
pub(crate) fn holds_stun(view: &View<'_>, holder: EntityId) -> bool {
    view.store.on(holder).any(|effect| effect.state.stunned)
}

/// Whether `effect` comes from the ability item `item` (the id's eight bytes as they are), as a
/// 0x10E's self path ties it (FACT `FUN_1407428b0`, the note's section 4.3): its source is the
/// item, as with f20 true, or the item is its caster with the source 0
/// ([`crate::abilities::ITEM_CAST_SOURCE`]), as with f20 false. A class switch ends these for
/// the items of the bar it leaves (module docs; the plan's rule, ours).
pub(crate) fn from_item(effect: &Effect, item: i64) -> bool {
    effect.source == Some(item)
        || (effect.source == Some(crate::abilities::ITEM_CAST_SOURCE)
            && effect.caster.0 as i64 == item)
}

/// Applies `prefab` to `holder` as a 0x10E's self path with f20 false puts it on its caster: cast
/// by the ability item `item` with the source 0 ([`crate::abilities::ITEM_CAST_SOURCE`]), as an
/// applier, at `now`, as [`apply`] does, except that a held copy of the prefab with the source 0 is
/// refreshed whatever item cast it (module docs): one copy per prefab, however many item ids a
/// client sends.
pub(crate) fn apply_item_cast(
    instance: &mut Instance,
    holder: EntityId,
    item: EntityId,
    prefab: &str,
    now: Instant,
) -> Application {
    let mut application = Application::default();
    let ask = Ask {
        holder,
        caster: item,
        source: Some(crate::abilities::ITEM_CAST_SOURCE),
        item_cast: true,
    };
    instance
        .effect_parts()
        .apply(ask, prefab, Via::Applier, now, 0, &mut application);
    // As in `apply`: the start hits of the damage over time it added land at once.
    let landed = instance.land_effect_hits(now);
    application.events.extend(landed.events);
    application.spawns.extend(landed.spawns);
    application
}

mod show;

#[cfg(test)]
mod tests;

// ----- docs/abilities-plan.md step 5: the stun, the damage over time and the shield -----
mod dot;
mod kinds;
mod shield;
mod stun;

pub(crate) use dot::{EFFECT_HIT_FLAG, EffectHit, MAX_EFFECT_HITS, apply_queued};
pub(crate) use shield::Incoming;
pub(crate) use stun::ai_flags;

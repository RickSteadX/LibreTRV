//! The hourly challenge: the world service
//! `challengeservice`'s 0x24E, whose f2 is the run on now, and the own entity's 0x250, the
//! player's statuses and the run they play (FACT fields; OBSERVED forms in the
//! goldens). Other players' 0x250 stays END (OBSERVED, 245 of 245).
//!
//! 0x250 f0 is an objectarray of `polymorphicobject`s in the category `ChallengeStatus`, each
//! `{0: "quest", 1: the status}` ([`QUEST_STATUS`]). A status changes in place: its delta is the
//! element at its index with the vector's count after it, the first such delta trvd sends of an
//! objectarray of polymorphicobjects. The client's reader resizes the vector to the count, then
//! reads the element into its slot, and the polymorphic visitor builds the class f0 names on a
//! fresh slot before f1 is read into it (FACT, `FUN_14091c9b0`; encoding.md section 3.1), so a new
//! status is the next index and an old one keeps its object.

use libretrv_codec::{RawMessage, Secret};
use libretrv_entity::{Body, BuildError, Delta, Obj, ObjectBuilder, UpdateBuilder, Val};

use libretrv_content::tables::CLAIM_MODIFIER_COMPONENT;

use super::abilities::effect_rpc;
use super::entities::entity_update;
use super::events::net_event_message;
use crate::world::net_event::{
    CHALLENGES_COMPONENT_ID, ON_DAILY_BONUS_GRANTED, ON_LEVEL_COMPLETED, Param, SET_QUANTITY_GAINED,
};

/// The own entity's challenges (FACT, component 0x250, index 296).
pub const CHALLENGES_COMPONENT: u64 = 0x250;

/// The `challengeservice` world service's run (FACT, component 0x24E, index 295).
pub const CHALLENGE_SERVICE_COMPONENT: u64 = 0x24e;

/// The kind a dungeon challenge's status is registered as, and its class in the schema (FACT,
/// `FUN_140634a50` under the category `ChallengeStatus`).
const QUEST: &str = "quest";
/// The schema's class of a `quest` status, its kind under the category `ChallengeStatus`.
pub const QUEST_STATUS: &str = "ChallengeStatus.quest";

/// The kind a coin game's status is registered as, and its class in the schema (FACT, the same
/// registry; every `minigame` challenge's key starts with [`MINIGAME_PREFIX`], FACT the table).
const MINIGAME: &str = "minigame";
/// See [`MINIGAME`].
const MINIGAME_STATUS: &str = "ChallengeStatus.minigame";
/// See [`MINIGAME`].
const MINIGAME_PREFIX: &str = "minigame_";

/// A status as the client shows it: the base status's three fields (FACT, `FUN_140636f50`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusShown {
    /// f0: the challenge key.
    pub key: String,
    /// f1: the progress toward the level's goal.
    pub progress: i64,
    /// f2: the level, from 1; above the highest, done.
    pub level: i64,
}

/// The own 0x250 at an entry; f7 is left out (ours).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChallengesShown {
    /// f0: the statuses, in first-play order.
    pub statuses: Vec<StatusShown>,
    /// f1: the bonus classes, class wire numbers (`KClassType`).
    pub bonus: Vec<i64>,
    /// f3: the running challenge's key, empty when the player plays none.
    pub key: String,
    /// f4: the run id, the run's start in Unix ms.
    pub run: i64,
    /// f5: the daily-bonus count.
    pub daily_left: i64,
    /// f6: the key whose alert was seen.
    pub seen: String,
}

/// A run as 0x24E f2 shows it (FACT fields, `FUN_1406375d0`).
#[derive(Debug, Clone, PartialEq)]
pub struct RunShown {
    /// f0: the start on the receiving world's clock, seconds (negative when the world began
    /// after it; OBSERVED).
    pub start_world: f64,
    /// f1: the duration, seconds.
    pub lasts_s: f32,
    /// f2: the challenge key.
    pub key: String,
    /// f5: the start, Unix ms: the run id.
    pub start_ms: i64,
}

/// The f0 element of `status`: `{0: "quest", 1: the status}`, the status with its class's two
/// sections, the second empty (OBSERVED form); a coin game's `minigame` alike.
fn status_record(status: &StatusShown) -> Result<Val, BuildError> {
    let (kind, class) = if status.key.starts_with(MINIGAME_PREFIX) {
        (MINIGAME, MINIGAME_STATUS)
    } else {
        (QUEST, QUEST_STATUS)
    };
    let mut held = ObjectBuilder::new(class)?;
    held.set_in(0, 0, Val::Str(status.key.clone()))?;
    held.set_in(0, 1, Val::Int(status.progress))?;
    held.set_in(0, 2, Val::Int(status.level))?;
    let record = Obj::new().with(0, Val::Str(kind.to_owned()));
    Ok(Val::Obj(record.with(1, held.into_val())))
}

fn bonus_list(bonus: &[i64]) -> Val {
    Val::List(bonus.iter().copied().map(Val::Int).collect())
}

/// f1 in a delta: the vector resized to `bonus` with each element set, no reset (OBSERVED at a
/// live start and end: "count 0, none set").
fn bonus_elements(bonus: &[i64]) -> Val {
    Val::Elements {
        count: bonus.len() as u64,
        items: (0..).zip(bonus.iter().copied().map(Val::Int)).collect(),
    }
}

/// The own entity's 0x250 of `shown`: f0, f1, f4 and f5 always, f3 and f6 when set.
///
/// # Errors
///
/// [`BuildError`] when a field does not fit the client's class, a bug here.
pub fn challenges_body(shown: &ChallengesShown) -> Result<Body, BuildError> {
    let mut body = Body::new(CHALLENGES_COMPONENT)?;
    let statuses = shown.statuses.iter().map(status_record);
    body.set(0, Val::List(statuses.collect::<Result<_, _>>()?))?;
    body.set(1, bonus_list(&shown.bonus))?;
    if !shown.key.is_empty() {
        body.set(3, Val::Str(shown.key.clone()))?;
    }
    body.set(4, Val::I64(shown.run))?;
    body.set(5, Val::Int(shown.daily_left))?;
    if !shown.seen.is_empty() {
        body.set(6, Val::Str(shown.seen.clone()))?;
    }
    Ok(body)
}

/// The 0x24E body of `run`, or of no run: f2 `{0: -1.0, 1: -1.0, 2: "", 5: -1}`, the 29 bytes of
/// every idle entry (OBSERVED).
#[must_use]
pub fn service_body(run: Option<&RunShown>) -> Vec<u8> {
    let (start_world, lasts_s, key, start_ms) = match run {
        Some(run) => (run.start_world, run.lasts_s, run.key.as_str(), run.start_ms),
        None => (-1.0, -1.0, "", -1),
    };
    let f2 = Obj::new()
        .with(0, Val::F64(start_world))
        .with(1, Val::F32(lasts_s))
        .with(2, Val::Str(key.to_owned()))
        .with(5, Val::I64(start_ms));
    let mut body = Body::new(CHALLENGE_SERVICE_COMPONENT).expect("0x24E is in the schema");
    body.set(2, Val::Obj(f2)).expect("f2 fits its class");
    body.encode()
}

/// The service entity `service`'s update to `run`: `WORLD_ENTITY_UPDATE {0: service, 1: the whole
/// 0x24E}` (OBSERVED, 48 B at a start and the idle bytes at an end; the `dungeon_marks` and
/// `world_health` form; a service whose id an entry swapped is not followed).
#[must_use]
pub fn service_update(service: u64, run: Option<&RunShown>) -> RawMessage {
    let mut update = UpdateBuilder::new();
    update.push_raw(CHALLENGE_SERVICE_COMPONENT, service_body(run));
    entity_update(service, &[update.bytes()])
}

/// The own 0x250 delta of the status at `index` of f0, whose count is then `count`.
///
/// # Errors
///
/// [`BuildError`] when the index is not below the count, a bug here.
pub fn status_at(index: u64, count: u64, status: &StatusShown) -> Result<Delta, BuildError> {
    let mut delta = Delta::new(CHALLENGES_COMPONENT)?;
    delta.set_index(0, count, index, status_record(status)?)?;
    Ok(delta)
}

/// The own 0x250 delta of the status at `index` of f0 after a gain, whose count is then `count`,
/// with f5 when `daily_left` is given (a tier's, or a day rolled).
///
/// # Errors
///
/// [`BuildError`] when the index is not below the count, a bug here.
pub fn progressed(
    index: u64,
    count: u64,
    status: &StatusShown,
    daily_left: Option<i64>,
) -> Result<Delta, BuildError> {
    let mut delta = status_at(index, count, status)?;
    if let Some(left) = daily_left {
        delta.set(5, Val::Int(left))?;
    }
    Ok(delta)
}

/// The own 0x250 delta of a run's start (FACT, `FUN_140638860`; OBSERVED f1, f3 and f4 at a live
/// start): f1 the bonus classes, f3 the key, f4 the run id; f6 when `seen` resets it, the status's
/// element `(index, count, status)` when it changed, f5 when the day rolled in the same tick.
///
/// # Errors
///
/// [`BuildError`] when a field does not fit the client's class, a bug here.
pub fn started(
    bonus: &[i64],
    key: &str,
    run: i64,
    seen: Option<&str>,
    status: Option<(u64, u64, &StatusShown)>,
    daily_left: Option<i64>,
) -> Result<Delta, BuildError> {
    let mut delta = match status {
        Some((index, count, status)) => status_at(index, count, status)?,
        None => Delta::new(CHALLENGES_COMPONENT)?,
    };
    delta.set(1, bonus_elements(bonus))?;
    delta.set(3, Val::Str(key.to_owned()))?;
    delta.set(4, Val::I64(run))?;
    if let Some(seen) = seen {
        delta.set(6, Val::Str(seen.to_owned()))?;
    }
    if let Some(left) = daily_left {
        delta.set(5, Val::Int(left))?;
    }
    Ok(delta)
}

/// The own 0x250 delta of a run's end for a player who played it: f1 empty, f3 "", f4 0, f6 ""
/// (FACT, `FUN_1406387b0`; OBSERVED the four at a live end).
///
/// # Errors
///
/// [`BuildError`] when a field does not fit the client's class, a bug here.
pub fn ended() -> Result<Delta, BuildError> {
    let mut delta = Delta::new(CHALLENGES_COMPONENT)?;
    delta.set(1, bonus_elements(&[]))?;
    delta.set(3, Val::Str(String::new()))?;
    delta.set(4, Val::I64(0))?;
    delta.set(6, Val::Str(String::new()))?;
    Ok(delta)
}

/// The own 0x250 delta of the alert seen: f6 `key` (FACT, `FUN_140639670`).
///
/// # Errors
///
/// [`BuildError`] when a field does not fit the client's class, a bug here.
pub fn seen(key: &str) -> Result<Delta, BuildError> {
    let mut delta = Delta::new(CHALLENGES_COMPONENT)?;
    delta.set(6, Val::Str(key.to_owned()))?;
    Ok(delta)
}

/// The own 0x250 delta of the daily-bonus count: f5 `left`.
///
/// # Errors
///
/// [`BuildError`] when a field does not fit the client's class, a bug here.
pub fn daily_left(left: i64) -> Result<Delta, BuildError> {
    let mut delta = Delta::new(CHALLENGES_COMPONENT)?;
    delta.set(5, Val::Int(left))?;
    Ok(delta)
}

/// `OnLevelCompleted (string key, int level)` on the own 0x250: tier `level` of `key` reached
/// (FACT, the authority's writer in `FUN_1406392b0`).
#[must_use]
pub fn level_completed(own: u64, key: &str, level: i64) -> RawMessage {
    let key = Param::Text(Secret::new(key.as_bytes().to_vec()));
    let params = [key, Param::Int(level)];
    net_event_message(own, ON_LEVEL_COMPLETED, &params, CHALLENGES_COMPONENT_ID)
}

/// `OnDailyBonusGranted ()` on the own 0x250: a tier's daily claim paid (FACT, `FUN_140639090`).
#[must_use]
pub fn daily_bonus_granted(own: u64) -> RawMessage {
    net_event_message(own, ON_DAILY_BONUS_GRANTED, &[], CHALLENGES_COMPONENT_ID)
}

/// `ReceiveEffectRPC {0: own, 1: (i64 effect, "SetQuantityGained", int 461, string (float
/// gained)·00), 4: 129}`: what the claim modifier `effect` the own entity `own` holds gave so far,
/// its s1 f2 (FACT, the authority's sender `FUN_1405d4b80` sends it on the effect's channel, the
/// client's reader `FUN_1405d4ac0`; ours the form, the one every official effect RPC has; a
/// Dragon Coin Boost's count).
#[must_use]
pub fn quantity_gained(own: u64, effect: u64, gained: i64) -> RawMessage {
    let rpc = (SET_QUANTITY_GAINED, CLAIM_MODIFIER_COMPONENT);
    effect_rpc(own, effect, rpc, &[Param::F32(gained as f32)])
}

#[cfg(test)]
mod tests {
    use libretrv_entity::{ComponentView, Schema};

    use super::*;

    fn status(key: &str, progress: i64, level: i64) -> StatusShown {
        StatusShown {
            key: key.to_owned(),
            progress,
            level,
        }
    }

    #[test]
    fn the_challenge_service_and_a_quest_status_build() {
        // The idle body every entry outside :00-:20 carries (OBSERVED game constant).
        let idle = "ae0206000000000000f0bf14000080bf280056ffffffffffffffff1e1e";
        let hex: String = service_body(None)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(hex, idle);

        let run = RunShown {
            start_world: -567.725,
            lasts_s: 1200.0,
            key: "highlands_quest".to_owned(),
            start_ms: 1_793_000_000_000,
        };
        let running = service_body(Some(&run));
        let view = ComponentView::parse(CHALLENGE_SERVICE_COMPONENT, &running).expect("reads");
        assert!(view.notes().is_empty(), "{:?}", view.notes());

        let shown = ChallengesShown {
            statuses: vec![
                status("highlands_quest", 3, 1),
                status("tundra_quest", 0, 4),
            ],
            bonus: vec![2, 7],
            key: "highlands_quest".to_owned(),
            run: run.start_ms,
            daily_left: 1,
            seen: String::new(),
        };
        let body = challenges_body(&shown).expect("builds").encode();
        let view = ComponentView::parse(CHALLENGES_COMPONENT, &body).expect("reads");
        assert!(view.notes().is_empty(), "{:?}", view.notes());
        let Some(Val::List(records)) = view.field(0) else {
            panic!("f0 holds the statuses");
        };
        assert_eq!(records.len(), 2);
        let Val::Obj(record) = &records[1] else {
            panic!("a record is an object");
        };
        let Some(Val::Obj(held)) = record.get(0, 1) else {
            panic!("f1 holds the status");
        };
        assert_eq!(held.get(0, 0), Some(&Val::Str("tundra_quest".to_owned())));
        assert_eq!(held.get(0, 2), Some(&Val::Int(4)));

        // The status class is the category's; 0x23A's `quest` objectives find none of it.
        let schema = Schema::get();
        let found = schema.polymorphic_class_in(Some("ChallengeStatus"), QUEST);
        assert_eq!(found.map(|(class, _)| class), Some(QUEST_STATUS));
        assert!(schema.polymorphic_class_in(None, QUEST).is_none());

        let start = started(
            &[2, 7],
            "highlands_quest",
            run.start_ms,
            Some(""),
            None,
            Some(1),
        );
        let grown = status_at(2, 3, &status("candy_quest", 0, 1));
        assert!(start.is_ok() && grown.is_ok() && ended().is_ok());
    }
}

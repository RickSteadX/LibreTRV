//! The player's objectives component 0x23A as its adventures fill it, whole at an entry and in the
//! deltas of an accept, a track, a step, a completion and a removal, and `OnCompletedObjective`.
//!
//! The forms are the official server's (OBSERVED: the c1 golden's accept and track of an Agency
//! adventure and its quest progress, the hub-world golden's auto adventure from its assignment to
//! its completion, s1's thread completions):
//!
//! | Field | Form |
//! |---|---|
//! | f6 | stringmap of polymorphic states, its element tag the count after the change; an accept is op 1, a step or a completion op 2, a removal op 3 |
//! | f8 | stringmap of `ObjectiveCompletion {0: Unix ms}`; a completion is op 1, an accept of one done before op 3 |
//! | f9 | the tracked id, a string |
//! | f11 | 12 ints, today's completions by category: whole as a vector delta of every index at a day's start, one index at a completion |
//!
//! A state is its type's name, then `{1: base, own}`: the base `{0: id, 1: 1 when hidden, 2: 1 once
//! completed, 6: the giver's entity id (fixed64), 7: the category, 8: {0: the end, Unix ms}, 9: {0:
//! the start}}`
//! and, for a type with one ([`own_section`]), the type's own section, the definition's own
//! fields copied as the file writes them
//! ([`libretrv_content::tables::Objective::own`]) with the progress in its field
//! ([`progress_field`]; a `metric`'s f2 is the counter at the hold instead, [`METRIC_BASELINE`]).
//! A step patches the own section alone; a completion the base's f2 and the progress at its goal
//! (OBSERVED, every official completion of a type with a progress field: `2:2`, `3:10`, `4:2`).
//!
//! A hidden state (base f1 = 1) gets no card in the client's Quests window and is never tracked:
//! the window's fill skips it (FACT `FUN_1401ac750`, called for every f6 state by `FUN_1401af4a0`
//! and for each changed one by `FUN_1403c2df0`), as the tracker's pick (`FUN_1402dd740`) and its
//! shown objective (`FUN_140723760`) do. Every other active, uncompleted state whose id the client's
//! book resolves gets a card: its title and description are the definition's name and description
//! keys, translated, and "OBJECTIVE COMPLETED!" stands in the description's place while the
//! description is empty or the progress equals the goal (FACT, activitytrackerui.swf
//! `PersonalObjectiveEntry.draw`, `isObjectiveComplete`). The official server set f1 on the steps
//! of the threads it kept out of sight, the hidden badge tips among them (OBSERVED, data/
//! golden_thread.yaml `hidden`).
//!
//! The completion frame (OBSERVED, the hub-world golden): `OnCompletedObjective (id)` on 285, then
//! one own update with the bag's slots, 0x23A and the 0x2E8 claim; trvd's world host
//! frames the claim's goods first (`crate::world::host`'s `adventures`).

use libretrv_codec::{RawMessage, Secret};
use libretrv_content::binfab::Element;
use libretrv_content::varint::{write_uleb, zigzag};
use libretrv_world::adventures::{Adventurer, Held};

use super::entities::entity_update;
use super::events::net_event_message;
use crate::world::net_event::{OBJECTIVES_COMPONENT_ID, ON_COMPLETED_OBJECTIVE, Param};

/// The objectives component (registry 285).
pub const OBJECTIVES_COMPONENT: u64 = 0x23a;

/// The token that ends an object section.
const END: u8 = 0x1e;
/// A string map entry's op: a fresh entry, then the value (op 1).
const OP_INSERT: u8 = 1;
/// The value read into the entry held (op 2).
const OP_PATCH: u8 = 2;
/// The entry removed (op 3).
const OP_REMOVE: u8 = 3;

/// The own field in which an objective type's state counts its progress: the one field its
/// status class flags 0x20 (FACT, each `ObjectiveStatus` visitor after the base's
/// `FUN_1407081c0`, e.g. `quest`'s `FUN_14071d570`, `interacted`'s `FUN_14071c850`,
/// `itemacquired`'s `FUN_14071c9f0`). `None` for a type without one, which the client counts
/// itself (`metric`, `statTotal`, `professionRank`) or which is met at once (`requestWorld`,
/// `equipped`, `activeUI`, `mounttype`, ...): nothing of a progress may be written into such a
/// state, whose own fields mean something else (`mounttype`'s f2).
#[must_use]
pub fn progress_field(kind: &str) -> Option<u64> {
    match kind.to_ascii_lowercase().as_str() {
        "trigger" | "deconstructlocked" | "tinyquestinstacompleted" => Some(1),
        "itemacquired" | "itemlooted" | "itemfished" | "craftingcomplete" | "npckilled"
        | "adventurecompleted" | "itemconsumed" | "itemdeconstructed" | "upgradematerial"
        | "tomelevel" | "itemupgrade" => Some(2),
        "quest" | "blockplaced" | "collectionunlock" => Some(3),
        "interacted" => Some(4),
        _ => None,
    }
}

/// Whether a state of `kind` has an own section after its base: not for the types whose status
/// class writes its base section alone (FACT: their vtables' slot 4 is the base's visitor
/// `FUN_1407081c0`, e.g. `starterclass`'s `0x14112b058`, `cornerstoneClaimed`'s `0x14112ab20`;
/// OBSERVED: the install's definitions of the first four close as `ae 01 1e 1e`, and the
/// new-account capture's `starterclass` entry and completion end their base with two ENDs). Such
/// a state is its base and the wrapper's END: an own section's END there is read by the client's
/// map reader as the next entry's op, which ends the map (FACT `FUN_14091d260` stops at an op
/// above 4), and every state after it, its completions and tracked one with it, is lost.
#[must_use]
pub fn own_section(kind: &str) -> bool {
    !matches!(
        kind.to_ascii_lowercase().as_str(),
        "starterclass"
            | "cornerstoneclaimed"
            | "equipgem"
            | "challengecompleted"
            | "mount"
            | "bomberroyale"
            | "tutorialstory"
    )
}

/// A `metric`'s own field 2, the counter when it was held, from which the client counts its
/// progress, 0 while the field is below 0 (FACT `FUN_140714040`); the class starts it at -1 (FACT
/// `FUN_14070c900`), so a state always says it, 0 too (OBSERVED: the official server set it at
/// each of 5 metric holds, inline or in an op 2 after, `2:0` among them).
pub const METRIC_BASELINE: u64 = 2;

/// The own field a state of `kind` writes when held, its value and whether it is written: a
/// `metric`'s counter at its hold always, another type's progress when there is any.
fn held_field(held: &Held, kind: &str) -> Option<(u64, i64, bool)> {
    if kind.eq_ignore_ascii_case("metric") {
        return Some((METRIC_BASELINE, held.baseline, true));
    }
    progress_field(kind).map(|at| (at, held.progress, held.progress != 0))
}

fn uleb(value: u64, out: &mut Vec<u8>) {
    write_uleb(value, out);
}

fn string(text: &str, out: &mut Vec<u8>) {
    uleb(text.len() as u64, out);
    out.extend_from_slice(text.as_bytes());
}

/// A string field.
fn string_field(number: u64, text: &str, out: &mut Vec<u8>) {
    uleb(Element::Scalar(8).token(number), out);
    string(text, out);
}

/// An int field, zigzag.
fn int_field(number: u64, value: i64, out: &mut Vec<u8>) {
    uleb(Element::Scalar(0).token(number), out);
    uleb(zigzag(value), out);
}

/// A timepoint field, `{0: Unix ms}` (OBSERVED).
fn time_field(number: u64, ms: i64, out: &mut Vec<u8>) {
    uleb(Element::Composite(2).token(number), out);
    uleb(Element::Scalar(6).token(0), out);
    out.extend_from_slice(&ms.to_le_bytes());
    out.push(END);
}

/// A held adventure's state as an op-1 element or a whole map's: its type, the base and the own
/// section where its type has one ([`own_section`]; module docs), as `definition` says; hidden as
/// its record's `SetHidden` last set it, else as the definition is.
#[must_use]
pub fn state(held: &Held, definition: Definition<'_>) -> Vec<u8> {
    let Definition { kind, own, hidden } = definition;
    let mut out = Vec::new();
    string_field(0, kind, &mut out);
    uleb(Element::Composite(2).token(1), &mut out);
    string_field(0, &held.id, &mut out);
    if held.hidden.unwrap_or(hidden) {
        int_field(1, 1, &mut out);
    }
    if held.done {
        int_field(2, 1, &mut out);
    }
    uleb(Element::Scalar(6).token(6), &mut out);
    out.extend_from_slice(&held.source.to_le_bytes());
    int_field(7, held.category, &mut out);
    if let Some(ends) = held.ends {
        time_field(8, ends, &mut out);
    }
    time_field(9, held.started, &mut out);
    out.push(END);
    if !own_section(kind) {
        out.push(END);
        return out;
    }
    // The held field goes in its place among the definition's, whose own value there it replaces.
    let field = held_field(held, kind);
    let mut pending = field.filter(|(.., written)| *written);
    for (number, bytes) in own {
        if let Some((at, value, _)) = pending.filter(|(at, ..)| at <= number) {
            int_field(at, value, &mut out);
            pending = None;
        }
        if field.is_some_and(|(at, ..)| at == *number) {
            continue;
        }
        out.extend_from_slice(bytes);
    }
    if let Some((at, value, _)) = pending {
        int_field(at, value, &mut out);
    }
    out.push(END);
    out.push(END);
    out
}

/// An op-2 element: the base's `base` fields and, for a type with one ([`own_section`]), the own
/// section's `own` fields (OBSERVED: `starterclass`'s completion `ae 01 20 02 1e 1e`).
fn patch(base: &[u8], own: Option<&[u8]>) -> Vec<u8> {
    let mut out = Vec::new();
    uleb(Element::Composite(2).token(1), &mut out);
    out.extend_from_slice(base);
    out.push(END);
    if let Some(own) = own {
        out.extend_from_slice(own);
        out.push(END);
    }
    out.push(END);
    out
}

/// A string map field in delta form: its element tag of `count`, then each `(op, key, element)`.
fn map_delta(number: u64, count: usize, entries: &[(u8, &str, Vec<u8>)], out: &mut Vec<u8>) {
    uleb(Element::Composite(7).token(number), out);
    uleb(Element::Composite(2).token(count as u64), out);
    for (op, key, element) in entries {
        out.push(*op);
        string(key, out);
        out.extend_from_slice(element);
    }
    out.extend_from_slice(&[0x04, 0x00]);
}

/// A string map field whole: its element tag, `X X2`, then each `01 key element`.
fn map_whole(number: u64, entries: &[(&str, Vec<u8>)], out: &mut Vec<u8>) {
    uleb(Element::Composite(7).token(number), out);
    uleb(Element::Composite(2).token(entries.len() as u64), out);
    out.extend_from_slice(&[0x00, 0x00]);
    for (key, element) in entries {
        out.push(OP_INSERT);
        string(key, out);
        out.extend_from_slice(element);
    }
    out.extend_from_slice(&[0x04, 0x00]);
}

/// An `ObjectiveCompletion` element.
fn completion(ms: i64) -> Vec<u8> {
    let mut out = Vec::new();
    uleb(Element::Scalar(6).token(0), &mut out);
    out.extend_from_slice(&ms.to_le_bytes());
    out.push(END);
    out
}

/// f11's indexes `at` in delta form, of 12.
fn counts_delta(today: &[i64], at: &[usize], out: &mut Vec<u8>) {
    uleb(Element::Composite(3).token(11), out);
    uleb(Element::Scalar(0).token(today.len() as u64), out);
    for &index in at {
        uleb(((index as u64) << 4) | 4, out);
        uleb(zigzag(today.get(index).copied().unwrap_or(0)), out);
    }
    out.push(0x08);
}

/// What a held state is written from besides its record (module docs).
#[derive(Debug, Clone, Copy)]
pub struct Definition<'a> {
    /// Its type's name.
    pub kind: &'a str,
    /// The definition's own fields.
    pub own: &'a [(u64, Vec<u8>)],
    /// Kept out of the client's Quests window and tracker (base f1).
    pub hidden: bool,
}

/// The whole 0x23A of an entry: f6 the active adventures `held` with their definitions, f8
/// `fixed` (trvd's own completions) and the adventurer's completions, f9 the tracked one, f11
/// today's counts (module docs).
#[must_use]
pub fn body(
    adventurer: &Adventurer,
    held: &[(&Held, Definition<'_>)],
    fixed: &[(&str, i64)],
) -> Vec<u8> {
    let mut out = Vec::new();
    if !held.is_empty() {
        let states: Vec<(&str, Vec<u8>)> = held
            .iter()
            .map(|(held, definition)| (held.id.as_str(), state(held, *definition)))
            .collect();
        map_whole(6, &states, &mut out);
    }
    let done = fixed
        .iter()
        .copied()
        .chain((adventurer.completed.iter()).map(|(id, ms)| (id.as_str(), *ms)));
    let done: Vec<(&str, Vec<u8>)> = done.map(|(id, ms)| (id, completion(ms))).collect();
    map_whole(8, &done, &mut out);
    if !adventurer.tracked.is_empty() {
        string_field(9, &adventurer.tracked, &mut out);
    }
    uleb(Element::Composite(3).token(11), &mut out);
    uleb(
        Element::Scalar(0).token(adventurer.today.len() as u64),
        &mut out,
    );
    out.push(0x00);
    for (index, count) in adventurer.today.iter().enumerate() {
        uleb(((index as u64) << 4) | 4, &mut out);
        uleb(zigzag(*count), &mut out);
    }
    out.push(0x08);
    cycles(&adventurer.cycles, &mut out);
    out.push(END);
    out
}

/// f13, each cyclic objective's `{0: cycle}`, and f14, the latest cycle (OBSERVED: f13
/// `{event_celestial_cyclic: {0: 2026}}` and f14 2026 at every December entry); nothing for none.
fn cycles(cycles: &std::collections::BTreeMap<String, i64>, out: &mut Vec<u8>) {
    let Some(&latest) = cycles.values().max() else {
        return;
    };
    let entries: Vec<(&str, Vec<u8>)> = (cycles.iter())
        .map(|(id, &cycle)| {
            let mut element = Vec::new();
            int_field(0, cycle, &mut element);
            element.push(END);
            (id.as_str(), element)
        })
        .collect();
    map_whole(13, &entries, out);
    int_field(14, latest, out);
}

/// A 0x23A delta's update of the own entity `own`.
fn update(own: u64, body: Vec<u8>) -> RawMessage {
    let mut component = Vec::new();
    uleb(OBJECTIVES_COMPONENT, &mut component);
    uleb(body.len() as u64, &mut component);
    component.extend_from_slice(&body);
    entity_update(own, &[component])
}

/// The 0x23A delta of an accept (OBSERVED, the c1 golden): f6 op 1 the state, of `held_count`
/// states after it; f8 op 3 its old completion when `was_done`, of `done_count` after it.
#[must_use]
pub fn accepted_delta(
    (held, definition): (&Held, Definition<'_>),
    held_count: usize,
    was_done: Option<usize>,
) -> Vec<u8> {
    let mut out = Vec::new();
    let element = state(held, definition);
    map_delta(6, held_count, &[(OP_INSERT, &held.id, element)], &mut out);
    if let Some(done_count) = was_done {
        map_delta(
            8,
            done_count,
            &[(OP_REMOVE, &held.id, Vec::new())],
            &mut out,
        );
    }
    out.push(END);
    out
}

/// The own update of an accept ([`accepted_delta`]).
#[must_use]
pub fn accepted(
    own: u64,
    held: (&Held, Definition<'_>),
    held_count: usize,
    was_done: Option<usize>,
) -> RawMessage {
    update(own, accepted_delta(held, held_count, was_done))
}

/// The own update of a track (OBSERVED, the c1 golden): f9 the tracked id, "" for none.
#[must_use]
pub fn tracked(own: u64, id: &str) -> RawMessage {
    let mut out = Vec::new();
    string_field(9, id, &mut out);
    out.push(END);
    update(own, out)
}

/// The own update of a step (OBSERVED, the c1 golden's quest): f6 op 2, the own section's progress
/// field `at` ([`progress_field`], of a type with an own section) at `progress`, of `held_count`
/// states.
#[must_use]
pub fn stepped(own: u64, id: &str, at: u64, progress: i64, held_count: usize) -> RawMessage {
    let mut field = Vec::new();
    int_field(at, progress, &mut field);
    let mut out = Vec::new();
    map_delta(
        6,
        held_count,
        &[(OP_PATCH, id, patch(&[], Some(&field)))],
        &mut out,
    );
    out.push(END);
    update(own, out)
}

/// The own update of a `SetHidden (id, hidden)` of a state of `kind` (INFERRED form: the
/// authority sets the state's base f1, FACT `FUN_1407268a0`, which replicates as a step does):
/// f6 op 2, the base's f1 at `hidden`, of `held_count` states.
#[must_use]
pub fn hidden(own: u64, id: &str, kind: &str, hidden: bool, held_count: usize) -> RawMessage {
    let mut base = Vec::new();
    int_field(1, i64::from(hidden), &mut base);
    let mut out = Vec::new();
    let element = patch(&base, own_section(kind).then_some(&[][..]));
    map_delta(6, held_count, &[(OP_PATCH, id, element)], &mut out);
    out.push(END);
    update(own, out)
}

/// A completion as its 0x23A delta tells it ([`completed_delta`]).
pub struct Completed<'a> {
    /// The objective.
    pub id: &'a str,
    /// Its type's name.
    pub kind: &'a str,
    /// Its goal, the count its progress reached.
    pub goal: i64,
    /// When, Unix ms.
    pub ms: i64,
    /// The states held after it, the next step's among them.
    pub held_count: usize,
    /// The completions after it.
    pub done_count: usize,
    /// Today's counts and its category, when the category's count took it.
    pub counted: Option<(&'a [i64], i64)>,
    /// The next step of its thread held with it, and that step's definition.
    pub next: Option<(&'a Held, Definition<'a>)>,
    /// The tracked one after it, "" for none, when it changed: the next step tracked with it, or
    /// none for a tracked one that nothing replaces.
    pub tracked: Option<&'a str>,
}

/// The 0x23A delta of a completion (OBSERVED, the hub-world golden's adventure and the new-account
/// capture's golden-thread steps, 14 of 14): f6 op 2 the base's f2 to 1 and the progress field
/// at the goal ([`progress_field`]), then op 1 the next step's state when one is held with it, of
/// `held_count`; f8 op 1 `{0: ms}`, of `done_count`; f9 the tracked one when it changed, ""
/// when the tracked one completed with nothing in its place (OBSERVED aw, 1 of 1); f11 the
/// category's count when it took the completion.
///
/// The f9 matters: an op 2 on an entry the client holds changes no entry of its map's change list
/// (FACT `FUN_140896f70`), so the client's change handler (`FUN_1403c2df0`) never sees that its
/// tracked objective completed and keeps tracking it, its tracker empty (`FUN_140723760`) and no
/// `TrackObjective` asked (`FUN_1403c24f0`) until its next entry; a changed f9 makes it pick the
/// next itself.
#[must_use]
pub fn completed_delta(completed: &Completed<'_>) -> Vec<u8> {
    let mut base = Vec::new();
    int_field(2, 1, &mut base);
    let mut own = Vec::new();
    if let Some(at) = progress_field(completed.kind) {
        int_field(at, completed.goal, &mut own);
    }
    let mut out = Vec::new();
    let element = patch(&base, own_section(completed.kind).then_some(own.as_slice()));
    let mut states = vec![(OP_PATCH, completed.id, element)];
    if let Some((held, definition)) = completed.next {
        states.push((OP_INSERT, &held.id, state(held, definition)));
    }
    map_delta(6, completed.held_count, &states, &mut out);
    let done = [(OP_INSERT, completed.id, completion(completed.ms))];
    map_delta(8, completed.done_count, &done, &mut out);
    if let Some(tracked) = completed.tracked {
        string_field(9, tracked, &mut out);
    }
    if let Some((today, category)) = completed.counted
        && let Ok(at) = usize::try_from(category)
    {
        counts_delta(today, &[at], &mut out);
    }
    out.push(END);
    out
}

/// What an admin's change of a thread changed of 0x23A ([`changed`]): each map's states or
/// completions taken out and put in, with its count after.
pub struct Changed<'a> {
    /// The states held after it.
    pub held_count: usize,
    /// The states taken out.
    pub held_out: Vec<&'a str>,
    /// The states put in, each with its definition.
    pub held_in: Vec<(&'a Held, Definition<'a>)>,
    /// The completions after it.
    pub done_count: usize,
    /// The completions taken out.
    pub done_out: Vec<&'a str>,
    /// The completions put in, each its id and Unix ms.
    pub done_in: Vec<(&'a str, i64)>,
    /// The tracked one after it, when it changed.
    pub tracked: Option<&'a str>,
}

/// The own update of an admin's change of a thread (ours, in the accept's and removal's forms):
/// f6 op 3 each state taken out and op 1 each put in, f8 op 3 and op 1 likewise, f9 when it
/// changed; a map nothing changed in is left out.
#[must_use]
pub fn changed(own: u64, change: &Changed<'_>) -> RawMessage {
    let mut out = Vec::new();
    let mut states: Vec<(u8, &str, Vec<u8>)> = (change.held_out.iter())
        .map(|id| (OP_REMOVE, *id, Vec::new()))
        .collect();
    for (held, definition) in &change.held_in {
        states.push((OP_INSERT, &held.id, state(held, *definition)));
    }
    if !states.is_empty() {
        map_delta(6, change.held_count, &states, &mut out);
    }
    let mut done: Vec<(u8, &str, Vec<u8>)> = (change.done_out.iter())
        .map(|id| (OP_REMOVE, *id, Vec::new()))
        .collect();
    for (id, ms) in &change.done_in {
        done.push((OP_INSERT, id, completion(*ms)));
    }
    if !done.is_empty() {
        map_delta(8, change.done_count, &done, &mut out);
    }
    if let Some(tracked) = change.tracked {
        string_field(9, tracked, &mut out);
    }
    out.push(END);
    update(own, out)
}

/// The own update of a removal, a give-up or an end (INFERRED form: f6 op 3), of `held_count`
/// states after it, and f9 "" when it was tracked.
#[must_use]
pub fn removed(own: u64, id: &str, held_count: usize, was_tracked: bool) -> RawMessage {
    let mut out = Vec::new();
    map_delta(6, held_count, &[(OP_REMOVE, id, Vec::new())], &mut out);
    if was_tracked {
        string_field(9, "", &mut out);
    }
    out.push(END);
    update(own, out)
}

/// The own update of a new day: f11 whole as a delta of every index (OBSERVED at a login).
#[must_use]
pub fn day_counts(own: u64, today: &[i64]) -> RawMessage {
    let mut out = Vec::new();
    let every: Vec<usize> = (0..today.len()).collect();
    counts_delta(today, &every, &mut out);
    out.push(END);
    update(own, out)
}

/// The component bytes of a delta body, framed as an update's (for an update with other
/// components).
#[must_use]
pub fn framed(body: &[u8]) -> Vec<u8> {
    let mut component = Vec::new();
    uleb(OBJECTIVES_COMPONENT, &mut component);
    uleb(body.len() as u64, &mut component);
    component.extend_from_slice(body);
    component
}

/// An adventure giver's `AdventureSourceComponent` (FACT, registry 411).
pub const SOURCE_COMPONENT: u64 = 0x336;

/// A giver's 0x336 over its prefab's with s1.0 the adventure `offer`, framed as an update's
/// component, for its spawn over the prefab. The client shows the giver's prompt only while s1.0
/// names an adventure (FACT `FUN_1405f5da0`, with s1.7 true and the player within 5 blocks), and
/// the prefabs leave it empty (FACT, the install); the official outpost giver was born with it
/// filled (OBSERVED, c1).
#[must_use]
pub fn offer_component(offer: &str) -> Vec<u8> {
    const IN_SCHEMA: &str = "0x336 s1.0 is a string of the component schema";
    let mut source = libretrv_entity::Delta::new(SOURCE_COMPONENT).expect(IN_SCHEMA);
    let offer = libretrv_entity::Val::Str(offer.to_owned());
    source.set_in(1, 0, offer).expect(IN_SCHEMA);
    let mut run = libretrv_entity::UpdateBuilder::new();
    run.push_delta(&source);
    run.bytes()
}

/// `OnCompletedObjective (id)` on the own 0x23A (FACT `FUN_140724f90`; OBSERVED first in its
/// frame).
#[must_use]
pub fn completed_event(own: u64, id: &str) -> RawMessage {
    let id = Param::Text(Secret::new(id.as_bytes().to_vec()));
    net_event_message(own, ON_COMPLETED_OBJECTIVE, &[id], OBJECTIVES_COMPONENT_ID)
}

#[cfg(test)]
mod tests {
    use super::*;
    use libretrv_content::binfab::{self, DeltaEntry, Value};

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len() / 2)
            .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap())
            .collect()
    }

    /// A shown state's definition.
    fn shown<'a>(kind: &'a str, own: &'a [(u64, Vec<u8>)]) -> Definition<'a> {
        Definition {
            kind,
            own,
            hidden: false,
        }
    }

    /// An accept, its track and a quest's step are written byte for byte as the c1 golden's
    /// (made-up ids, times and counts in place of the golden's).
    #[test]
    fn an_accept_a_track_and_a_step_are_the_official_bytes() {
        let held = Held {
            id: "adv".into(),
            category: 5,
            source: 44,
            started: 0x0000_019a_1000_0000,
            ends: Some(0x0000_019a_1001_0000),
            ..Held::default()
        };
        // The quest's own fields as the definition writes them: f0 [] of strings, f2 count 5.
        let own = [(0, hex("3e080008")), (2, hex("200a"))];
        let delta = accepted_delta((&held, shown("quest", &own)), 37, Some(172));
        let golden = concat!(
            "fe06ae2501",
            "03616476",
            "08057175657374",
            "ae01",
            "0803616476",
            "662c00000000000000",
            "700a",
            "ae0806000001109a0100001e",
            "ae0906000000109a0100001e",
            "1e",
            "3e080008",
            "200a",
            "1e1e",
            "0400",
            "fe08aeac0103",
            "03616476",
            "0400",
            "1e",
        );
        // The golden writes the empty filter list in delta form (`3e 08 08`); trvd copies the
        // definition's whole form, which the client's reader takes alike (module docs of binfab).
        assert_eq!(delta, hex(golden));
        let track = tracked(1, "adv");
        let body = track.field(1).unwrap().value.as_bytes().unwrap().to_vec();
        assert_eq!(body, hex("ba04079801036164761e"));
        let step = stepped(1, "adv", 3, 1, 37);
        let body = step.field(1).unwrap().value.as_bytes().unwrap().to_vec();
        assert_eq!(body, hex("ba0413fe06ae250203616476ae011e30021e1e04001e"));
    }

    /// A state of a type whose class writes its base section alone (`starterclass`, the tutorial's
    /// first step) ends as the new-account capture's: its base's END, then the wrapper's, in its
    /// entry element, its completion's op 2 (`ae 01 20 02 1e 1e`) and a `SetHidden`'s, so the
    /// client's map reader finds the next entry's op after it.
    #[test]
    fn a_one_section_state_ends_as_the_official_starterclass() {
        const ID: &str = "golden_thread_adventureworld_select_starter_class";
        let text = |s: &str| s.bytes().map(|b| format!("{b:02x}")).collect::<String>();
        let held = Held {
            id: ID.into(),
            category: 1,
            started: 0x0000_019a_2000_0000,
            ..Held::default()
        };
        let element = state(&held, shown("starterclass", &[]));
        let golden = format!(
            "080c{}ae010831{}66{}7002ae0906{}1e1e1e",
            text("starterclass"),
            text(ID),
            "0000000000000000",
            "000000209a010000",
        );
        assert_eq!(element, hex(&golden));

        let delta = completed_delta(&Completed {
            id: ID,
            kind: "starterclass",
            goal: 1,
            ms: 7,
            held_count: 1,
            done_count: 1,
            counted: None,
            next: None,
            tracked: None,
        });
        let patched = format!("fe06ae010231{}ae0120021e1e0400", text(ID));
        assert!(delta.starts_with(&hex(&patched)), "{delta:02x?}");

        let hide = hidden(1, ID, "starterclass", true, 1);
        let body = hide.field(1).unwrap().value.as_bytes().unwrap().to_vec();
        assert!(body.ends_with(&hex("ae0110021e1e04001e")), "{body:02x?}");
        // A type with an own section keeps its empty one.
        let hide = hidden(1, "adv", "quest", true, 1);
        let body = hide.field(1).unwrap().value.as_bytes().unwrap().to_vec();
        assert!(body.ends_with(&hex("ae0110021e1e1e04001e")), "{body:02x?}");
    }

    /// A completion and an entry's whole body read back as the client reads them: the op-2 state,
    /// the completion and the category's count; the entry's twelve counts and its states.
    #[test]
    fn a_completion_and_an_entry_read_back_as_written() {
        let today = [0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0];
        let delta = completed_delta(&Completed {
            id: "pebble",
            kind: "npckilled",
            goal: 2,
            ms: 7,
            held_count: 1,
            done_count: 3,
            counted: Some((&today, 6)),
            next: None,
            tracked: None,
        });
        let doc = binfab::parse_sections_delta(&delta);
        assert!(doc.is_complete(), "{doc}");
        let root = doc.root().unwrap();
        let Some(Value::StringMapDelta {
            count: 1, entries, ..
        }) = root.get(6)
        else {
            panic!("f6: {:?}", root.get(6));
        };
        assert!(matches!(entries[0].1, DeltaEntry::Update(_)));
        let Some(Value::VectorDelta {
            count: 12, entries, ..
        }) = root.get(11)
        else {
            panic!("f11");
        };
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].1.as_zigzag(), Some(2));

        let mut adventurer = Adventurer::new(1_792_000_800_000);
        let held = Held {
            id: "pebble".into(),
            category: 6,
            progress: 4,
            ..Held::default()
        };
        adventurer.held.push(held.clone());
        adventurer.tracked = "pebble".into();
        let own = [
            (0, hex("3e080008")),
            (1, hex("101e")),
            (3, hex("be03000008")),
        ];
        let whole = body(
            &adventurer,
            &[(&held, shown("npckilled", &own))],
            &[("recall", 9)],
        );
        let doc = binfab::parse_sections(&whole);
        assert!(doc.is_complete(), "{doc}");
        let root = doc.root().unwrap();
        let Some(Value::StringMap { entries, .. }) = root.get(6) else {
            panic!("f6 whole");
        };
        assert_eq!(entries.len(), 1);
        assert_eq!(root.str(9), Some("pebble"));
        assert_eq!(root.items(11).map(<[_]>::len), Some(12));
        // The progress lands between the own f1 and f3, as the official itemacquired's.
        let state = state(&held, shown("npckilled", &own));
        let at = state.windows(2).position(|w| w == [0x20, 0x08]).unwrap();
        assert!(state.windows(2).position(|w| w == [0x10, 0x1e]).unwrap() < at);
    }
}

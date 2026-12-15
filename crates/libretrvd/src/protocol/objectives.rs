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
//! A state is its type's name, then `{1: sections}` and the container's END: one section per class
//! of its status chain, the base first, each closed by END. The client reads as many as the class
//! it names has (FACT 103-457: each status class's visitor writes its fields and END after its
//! parent's, from the base's `FUN_1407081c0`), so a state with one too few or too many is read on
//! into the next entry's bytes, its op is no op (`FUN_14091d260` stops at an op above 4) and every
//! state after it is lost, its completions and tracked one with it ([`reader`]). The base is `{0:
//! id, 1: 1 when hidden, 2: 1 once completed, 6: the giver's entity id (fixed64), 7: the category,
//! 8: {0: the end, Unix ms}, 9: {0: the start}}`; after it come the definition's own sections
//! ([`libretrv_content::tables::Objective::own`], as many as its classes below the base: none for
//! `starterclass`, two for `objectivesetall`, one for every other type the install defines),
//! copied as the file writes them, with what the record holds in place: the progress in its field
//! ([`progress_field`]), a `metric`'s counter at the hold ([`METRIC_BASELINE`]), a set's parts
//! ([`Definition`]). A step patches the own sections alone; a completion the base's f2 and the
//! progress at its goal (OBSERVED, every official completion of a type with a progress field: `2:2`,
//! `3:10`, `4:2`).
//!
//! A set's parts (its first own section's f0) are statuses too, each its base and its own sections:
//! the base's f2 set once the part is met and the progress in its field (OBSERVED, every set of the
//! captures: `adventurecompleted`, `interacted`, `itemacquired` ... parts, one of them done). The
//! client counts an `objectivesetany` by its parts whose base f2 is set, of 1 (FACT `FUN_140708b80`,
//! its status class's slot 10), and an `objectivesetall` by its own f0, of its parts (FACT slot 10
//! `[+0x3f8]`, the f0 of its visitor `FUN_140709040`; slot 11 `[+0x348]`; OBSERVED f0 1 with one
//! part done, 0 with none).
//!
//! A hidden state (base f1 = 1) gets no card in the client's Quests window and is never tracked:
//! the window's fill skips it (FACT `FUN_1401ac750`, called for every f6 state by `FUN_1401af4a0`
//! and for each changed one by `FUN_1403c2df0`), as the tracker's pick (`FUN_1402dd740`) and its
//! shown objective (`FUN_140723760`) do. Every other active, uncompleted state whose id the client's
//! book resolves gets a card: its title and description are the definition's name and description
//! keys, translated, its progress and goal the status's slots 10 and 11 (FACT `FUN_1401ac750`), and
//! "OBJECTIVE COMPLETED!" stands in the description's place while the description is empty or the
//! progress equals the goal (FACT, activitytrackerui.swf `PersonalObjectiveEntry.draw`,
//! `isObjectiveComplete`). The official server set f1 on the steps of the threads it kept out of
//! sight, the hidden badge tips among them (OBSERVED, data/golden_thread.yaml `hidden`).
//!
//! The completion frame (OBSERVED, the hub-world golden): `OnCompletedObjective (id)` on 285, then
//! one own update with the bag's slots, 0x23A and the 0x2E8 claim; trvd's world host
//! frames the claim's goods first (`crate::world::host`'s `adventures`).

pub mod reader;

use libretrv_codec::{RawMessage, Secret};
use libretrv_content::binfab::Element;
use libretrv_content::tables::{Objective, Section};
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

/// Where a state of a type counts its progress: the field the card reads as its progress (FACT,
/// each status class's slot 10, `FUN_1401ac750` calls it through vtable +0x50), the one its visitor
/// flags 0x20 (0x22 for `jump` and `walk`; e.g. `quest`'s `FUN_14071d570`, `interacted`'s
/// `FUN_14071c850`, `walk`'s `FUN_14071dba0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    /// Its own section, 0 the first after the base.
    pub section: usize,
    /// Its field.
    pub field: u64,
    /// Whether the class keeps it as a float, written as four bytes (FACT: `walk`'s slot 10 reads
    /// `CVTTSS2SI [+0x350]`, its f2); else an int.
    pub float: bool,
}

/// The field in which a state of `kind` counts its progress ([`Progress`]). `None` for a type
/// whose card counts something else: its base f2, of 1 (FACT: slot 10 `FUN_140708400` and slot 11
/// 1 for `classlevel`, `classprestigelevel`, `mastery`, `statTotal`, `professionRank`,
/// `requestWorld`, `equipped`, `activeUI`, `mounttype`, `upgradepath`, `subclassequipped` and the
/// one-section types), a `metric`'s counter since its hold (slot 10 `FUN_140714040` against own f2,
/// [`METRIC_BASELINE`]), an `objectivesetany`'s parts met (`FUN_140708b80`) or an
/// `objectivesetall`'s own f0, which the record's parts give ([`state`]). Nothing of a progress may
/// be written into such a state, whose own fields mean something else (`mounttype`'s f2).
#[must_use]
pub fn progress_field(kind: &str) -> Option<Progress> {
    let int = |field| {
        Some(Progress {
            section: 0,
            field,
            float: false,
        })
    };
    match kind.to_ascii_lowercase().as_str() {
        "trigger" | "deconstructlocked" | "tinyquestinstacompleted" | "jump" => int(1),
        "itemacquired" | "itemlooted" | "itemfished" | "craftingcomplete" | "npckilled"
        | "adventurecompleted" | "itemconsumed" | "itemdeconstructed" | "upgradematerial"
        | "tomelevel" | "itemupgrade" => int(2),
        "walk" => Some(Progress {
            section: 0,
            field: 2,
            float: true,
        }),
        "quest" | "blockplaced" | "collectionunlock" => int(3),
        "interacted" => int(4),
        _ => None,
    }
}

/// A `metric`'s own field 2, the counter when it was held, from which the client counts its
/// progress, 0 while the field is below 0 (FACT `FUN_140714040`); the class starts it at -1 (FACT
/// `FUN_14070c900`), so a state always says it, 0 too (OBSERVED: the official server set it at
/// each of 5 metric holds, inline or in an op 2 after, `2:0` among them).
pub const METRIC_BASELINE: u64 = 2;

/// An `objectivesetall`'s own section and field that count its parts met (module docs).
const SET_ALL_MET: (usize, u64) = (1, 0);

/// Whether `kind` is a set, whose parts are statuses in its first own section's f0.
fn is_set(kind: &str) -> bool {
    kind.eq_ignore_ascii_case("objectivesetany") || kind.eq_ignore_ascii_case("objectivesetall")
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

/// A float field, four bytes.
fn float_field(number: u64, value: f32, out: &mut Vec<u8>) {
    uleb(Element::Scalar(4).token(number), out);
    out.extend_from_slice(&value.to_le_bytes());
}

/// A timepoint field, `{0: Unix ms}` (OBSERVED).
fn time_field(number: u64, ms: i64, out: &mut Vec<u8>) {
    uleb(Element::Composite(2).token(number), out);
    uleb(Element::Scalar(6).token(0), out);
    out.extend_from_slice(&ms.to_le_bytes());
    out.push(END);
}

/// A field the record holds in its place among a definition's: its own section, its number and its
/// bytes, token and value.
type Kept = (usize, u64, Vec<u8>);

/// The progress `value` in its field `at`.
fn progress_bytes(at: Progress, value: i64) -> Kept {
    let mut bytes = Vec::new();
    if at.float {
        #[allow(clippy::cast_precision_loss)]
        float_field(at.field, value as f32, &mut bytes);
    } else {
        int_field(at.field, value, &mut bytes);
    }
    (at.section, at.field, bytes)
}

/// An int field of an own section.
fn int_kept((section, field): (usize, u64), value: i64) -> Kept {
    let mut bytes = Vec::new();
    int_field(field, value, &mut bytes);
    (section, field, bytes)
}

/// Whether a set's part `part` is met at `progress` (a count of 0 counts as 1).
fn part_met(part: &Objective, progress: i64) -> bool {
    progress >= part.count.max(1)
}

/// A set's parts as `held` holds them: its first own section's f0, each part's status whole
/// ([`part_state`]), and an `objectivesetall`'s parts met in its own f0 (module docs).
fn set_fields(held: &Held, objective: &Objective) -> Vec<Kept> {
    let progress = |name: &str| held.parts.get(name).copied().unwrap_or(0);
    let parts: Vec<(&str, Vec<u8>)> = (objective.any.iter())
        .map(|(name, part)| (name.as_str(), part_state(part, progress(name))))
        .collect();
    let mut map = Vec::new();
    map_whole(0, &parts, &mut map);
    let mut kept = vec![(0, 0, map)];
    if objective.kind.eq_ignore_ascii_case("objectivesetall") {
        let met = (objective.any.iter()).filter(|(name, part)| part_met(part, progress(name)));
        let met = i64::try_from(met.count()).unwrap_or(i64::MAX);
        kept.push(int_kept(SET_ALL_MET, met));
    }
    kept
}

/// A set's part at `progress`: its type, its base (f2 once met) and its own sections with the
/// progress in its field.
fn part_state(part: &Objective, progress: i64) -> Vec<u8> {
    let mut out = Vec::new();
    string_field(0, &part.kind, &mut out);
    uleb(Element::Composite(2).token(1), &mut out);
    if part_met(part, progress) {
        int_field(2, 1, &mut out);
    }
    out.push(END);
    let at = progress_field(&part.kind).filter(|_| progress != 0);
    let kept: Vec<Kept> = at
        .map(|at| progress_bytes(at, progress))
        .into_iter()
        .collect();
    own_sections(&part.own, &kept, &mut out);
    out.push(END);
    out
}

/// What `held` keeps in its state's own sections in place of its definition's: a `metric`'s counter
/// at the hold always, another type's progress when there is any, a set's parts.
fn held_fields(held: &Held, objective: &Objective) -> Vec<Kept> {
    if objective.kind.eq_ignore_ascii_case("metric") {
        return vec![int_kept((0, METRIC_BASELINE), held.baseline)];
    }
    if is_set(&objective.kind) {
        return set_fields(held, objective);
    }
    let at = progress_field(&objective.kind).filter(|_| held.progress != 0);
    at.map(|at| progress_bytes(at, held.progress))
        .into_iter()
        .collect()
}

/// The definition's own sections `own`, each with the fields `kept` holds for it in their places
/// (a definition's field of the same number left out), each closed by END.
fn own_sections(own: &[Section], kept: &[Kept], out: &mut Vec<u8>) {
    for (at, section) in own.iter().enumerate() {
        let mut mine: Vec<&Kept> = kept.iter().filter(|(of, ..)| *of == at).collect();
        mine.sort_by_key(|(_, number, _)| *number);
        let mut mine = mine.into_iter().peekable();
        for (number, bytes) in section {
            while let Some((_, _, kept)) = mine.next_if(|(_, kept, _)| kept <= number) {
                out.extend_from_slice(kept);
            }
            if kept.iter().any(|(of, kept, _)| *of == at && kept == number) {
                continue;
            }
            out.extend_from_slice(bytes);
        }
        for (_, _, kept) in mine {
            out.extend_from_slice(kept);
        }
        out.push(END);
    }
}

/// A held adventure's state as an op-1 element or a whole map's: its type, the base, then the
/// definition's own sections with what the record holds in place (module docs); hidden as its
/// record's `SetHidden` last set it, else as the definition is.
#[must_use]
pub fn state(held: &Held, definition: Definition<'_>) -> Vec<u8> {
    let Definition { objective, hidden } = definition;
    let mut out = Vec::new();
    string_field(0, &objective.kind, &mut out);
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
    own_sections(&objective.own, &held_fields(held, objective), &mut out);
    out.push(END);
    out
}

/// An op-2 element of a state of `objective`: the base's `base` fields and each own section's
/// `kept` fields alone, every section the client reads closed (OBSERVED: `starterclass`'s
/// completion `ae 01 20 02 1e 1e`, a quest's step `ae 01 1e 30 02 1e 1e`).
fn patch(base: &[u8], objective: &Objective, kept: &[Kept]) -> Vec<u8> {
    let mut out = Vec::new();
    uleb(Element::Composite(2).token(1), &mut out);
    out.extend_from_slice(base);
    out.push(END);
    for at in 0..objective.own.len() {
        let mut mine: Vec<&Kept> = kept.iter().filter(|(of, ..)| *of == at).collect();
        mine.sort_by_key(|(_, number, _)| *number);
        for (_, _, bytes) in mine {
            out.extend_from_slice(bytes);
        }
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
    /// Its objective: its type, its own sections and a set's parts.
    pub objective: &'a Objective,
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

/// The own update of a step of `held` (OBSERVED, the c1 golden's quest): f6 op 2, its own
/// sections with what the record holds in place of the definition's ([`state`]), the progress in
/// its field or a set's parts, of `held_count` states; `None` for a type whose card counts nothing
/// the record holds ([`progress_field`]).
#[must_use]
pub fn stepped(
    own: u64,
    (held, definition): (&Held, Definition<'_>),
    held_count: usize,
) -> Option<RawMessage> {
    let objective = definition.objective;
    let kept = if is_set(&objective.kind) {
        set_fields(held, objective)
    } else {
        let at = progress_field(&objective.kind)?;
        vec![progress_bytes(at, held.progress)]
    };
    let mut out = Vec::new();
    let element = patch(&[], objective, &kept);
    map_delta(6, held_count, &[(OP_PATCH, &held.id, element)], &mut out);
    out.push(END);
    Some(update(own, out))
}

/// The own update of a `SetHidden (id, hidden)` of a state of `definition` (INFERRED form: the
/// authority sets the state's base f1, FACT `FUN_1407268a0`, which replicates as a step does):
/// f6 op 2, the base's f1 at `hidden` and its own sections empty, of `held_count` states.
#[must_use]
pub fn hidden(
    own: u64,
    id: &str,
    definition: Definition<'_>,
    hidden: bool,
    held_count: usize,
) -> RawMessage {
    let mut base = Vec::new();
    int_field(1, i64::from(hidden), &mut base);
    let mut out = Vec::new();
    let element = patch(&base, definition.objective, &[]);
    map_delta(6, held_count, &[(OP_PATCH, id, element)], &mut out);
    out.push(END);
    update(own, out)
}

/// A completion as its 0x23A delta tells it ([`completed_delta`]).
pub struct Completed<'a> {
    /// The objective.
    pub id: &'a str,
    /// Its definition.
    pub definition: Definition<'a>,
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
/// at the goal ([`progress_field`]; an `objectivesetall`'s parts met all of them, an
/// `objectivesetany`'s own sections empty, OBSERVED na), then op 1 the next step's state when one
/// is held with it, of `held_count`; f8 op 1 `{0: ms}`, of `done_count`; f9 the tracked one when it
/// changed, "" when the tracked one completed with nothing in its place (OBSERVED aw, 1 of 1); f11
/// the category's count when it took the completion.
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
    let objective = completed.definition.objective;
    let mut kept: Vec<Kept> = (progress_field(&objective.kind).into_iter())
        .map(|at| progress_bytes(at, completed.goal))
        .collect();
    if objective.kind.eq_ignore_ascii_case("objectivesetall") {
        let parts = i64::try_from(objective.any.len()).unwrap_or(i64::MAX);
        kept.push(int_kept(SET_ALL_MET, parts));
    }
    let mut out = Vec::new();
    let element = patch(&base, objective, &kept);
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

/// The own update of the removals, give-ups or ends `ids` of one change (INFERRED form: f6 op 3
/// each), of `held_count` states after them all, and f9 "" when the tracked one was among them.
/// One map delta carries them all: its element tag is the count after the change, so an update
/// per removal would tell each the count after the last.
#[must_use]
pub fn removed(own: u64, ids: &[&str], held_count: usize, was_tracked: bool) -> RawMessage {
    let mut out = Vec::new();
    let gone: Vec<(u8, &str, Vec<u8>)> = (ids.iter())
        .map(|id| (OP_REMOVE, *id, Vec::new()))
        .collect();
    map_delta(6, held_count, &gone, &mut out);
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
    use super::reader::{self, Model, Status};
    use super::*;
    use libretrv_content::binfab::{self, DeltaEntry, Value};
    use libretrv_content::tables::{Activities, Activity};
    use libretrv_world::golden_thread::ThreadData;

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len() / 2)
            .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap())
            .collect()
    }

    /// An objective of `kind` with the own sections `own`.
    fn objective(kind: &str, own: Vec<Section>) -> Objective {
        Objective {
            kind: kind.into(),
            own,
            count: 1,
            ..Objective::default()
        }
    }

    /// A shown state's definition.
    fn shown(objective: &Objective) -> Definition<'_> {
        Definition {
            objective,
            hidden: false,
        }
    }

    /// The 0x23A of an own update.
    fn body_of(update: &RawMessage) -> Vec<u8> {
        let list = update.field(1).unwrap().value.as_bytes().unwrap();
        let components = crate::protocol::delves::full::components(list).unwrap();
        let mut objectives = components
            .into_iter()
            .filter(|(of, _)| *of == OBJECTIVES_COMPONENT);
        objectives.next().unwrap().1
    }

    /// An accept, its track and a quest's step are written byte for byte as the c1 golden's
    /// (made-up ids, times and counts in place of the golden's).
    #[test]
    fn an_accept_a_track_and_a_step_are_the_official_bytes() {
        let mut held = Held {
            id: "adv".into(),
            category: 5,
            source: 44,
            started: 0x0000_019a_1000_0000,
            ends: Some(0x0000_019a_1001_0000),
            ..Held::default()
        };
        // The quest's own fields as the definition writes them: f0 [] of strings, f2 count 5.
        let quest = objective("quest", vec![vec![(0, hex("3e080008")), (2, hex("200a"))]]);
        let delta = accepted_delta((&held, shown(&quest)), 37, Some(172));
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
        held.progress = 1;
        let step = stepped(1, (&held, shown(&quest)), 37).unwrap();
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
        let starter = objective("starterclass", Vec::new());
        let element = state(&held, shown(&starter));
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
            definition: shown(&starter),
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

        let hide = hidden(1, ID, shown(&starter), true, 1);
        let body = hide.field(1).unwrap().value.as_bytes().unwrap().to_vec();
        assert!(body.ends_with(&hex("ae0110021e1e04001e")), "{body:02x?}");
        // A type with an own section keeps its empty one.
        let quest = objective("quest", vec![Vec::new()]);
        let hide = hidden(1, "adv", shown(&quest), true, 1);
        let body = hide.field(1).unwrap().value.as_bytes().unwrap().to_vec();
        assert!(body.ends_with(&hex("ae0110021e1e1e04001e")), "{body:02x?}");
    }

    /// A completion and an entry's whole body read back as the client reads them: the op-2 state,
    /// the completion and the category's count; the entry's twelve counts and its states.
    #[test]
    fn a_completion_and_an_entry_read_back_as_written() {
        let today = [0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0];
        let own = vec![
            (0, hex("3e080008")),
            (1, hex("101e")),
            (3, hex("be03000008")),
        ];
        let npc = objective("npckilled", vec![own]);
        let delta = completed_delta(&Completed {
            id: "pebble",
            definition: shown(&npc),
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
        let whole = body(&adventurer, &[(&held, shown(&npc))], &[("recall", 9)]);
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
        let state = state(&held, shown(&npc));
        let at = state.windows(2).position(|w| w == [0x20, 0x08]).unwrap();
        assert!(state.windows(2).position(|w| w == [0x10, 0x1e]).unwrap() < at);
    }

    /// An `objectivesetall` (three sections), a `walk` (a float progress) and a `starterclass` (one)
    /// held together read whole through the client's model in a body and in each delta after it,
    /// the set's parts as statuses and its parts met in its own f0; two ends of one tick go out in
    /// one removal that tells the count after both (G11).
    #[test]
    fn sets_walks_and_two_ends_of_one_tick_read_whole_through_the_client() {
        let part = |kind: &str, count: i64| {
            let mut part = objective(kind, vec![vec![(2, hex("2004"))]]);
            part.count = count;
            part
        };
        let mut set = objective(
            "objectivesetall",
            vec![vec![(0, hex("7e0000000400"))], Vec::new()],
        );
        set.any = vec![
            ("a".into(), part("npckilled", 2)),
            ("b".into(), part("quest", 2)),
        ];
        let walk = objective("walk", vec![vec![(0, hex("0014"))]]);
        let starter = objective("starterclass", Vec::new());
        let objectives = [("set", &set), ("walk", &walk), ("start", &starter)];
        let mut adventurer = Adventurer::new(1_792_000_800_000);
        for (id, _) in objectives {
            adventurer.held.push(Held {
                id: id.into(),
                ..Held::default()
            });
        }
        adventurer.held[0].parts = [("a".into(), 2), ("b".into(), 1)].into();
        adventurer.held[1].progress = 3;
        let definitions: Vec<(&Held, Definition<'_>)> = (adventurer.held.iter())
            .zip(objectives)
            .map(|(held, (_, objective))| (held, shown(objective)))
            .collect();
        let mut client = Model::new();
        let entry = client.read(&body(&adventurer, &definitions, &[])).unwrap();
        let states: Vec<&Status> = entry.entries(6).iter().filter_map(|e| e.status()).collect();
        let sections: Vec<usize> = states.iter().map(|status| status.sections.len()).collect();
        assert_eq!(sections, [3, 2, 1]);
        // The set's parts met, and its first part's base f2.
        assert_eq!(states[0].int(2, 0), Some(1));
        let Some(reader::Value::Entries(parts)) = (states[0].sections[1].iter())
            .find(|field| field.number == 0)
            .map(|field| &field.value)
        else {
            panic!("the set's parts");
        };
        let parts = parts.iter().filter_map(reader::Entry::status);
        let met: Vec<Option<i64>> = parts.map(|part| part.int(0, 2)).collect();
        assert_eq!(met, [Some(1), None]);
        // The walk's progress, a float.
        let walked = states[1].sections[1].iter().find(|field| field.number == 2);
        assert_eq!(
            walked.map(|f| &f.value),
            Some(&reader::Value::Fixed32(3.0f32.to_bits()))
        );

        for (held, definition) in &definitions {
            if let Some(step) = stepped(1, (held, *definition), 3) {
                client.read(&body_of(&step)).unwrap();
            }
            let hide = hidden(1, &held.id, *definition, true, 3);
            client.read(&body_of(&hide)).unwrap();
        }
        let gone = removed(1, &["set", "start"], 1, false);
        let read = client.read(&body_of(&gone)).unwrap();
        assert_eq!(read.entries(6).len(), 2);
        assert_eq!(client.held(), ["walk"]);
        // The map's element tag says 1, the count after both.
        let tag = Element::Composite(2).token(1);
        let opened = [0xfe, 0x06, u8::try_from(tag).unwrap(), 0x01];
        assert!(body_of(&gone).starts_with(&opened));
    }

    /// The install `TRV_INSTALL` names, if it is set and there.
    fn install() -> Option<libretrv_content::Install> {
        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            eprintln!("TRV_INSTALL is not set: skipped");
            return None;
        };
        let root = std::path::PathBuf::from(root);
        if !root.join("manifest.txt").is_file() {
            eprintln!("no TRV install at {}: skipped", root.display());
            return None;
        }
        Some(libretrv_content::Install::open(root).expect("the install opens"))
    }

    /// Each own section's (field, wire) pairs.
    type Signature = &'static [&'static [(u64, u64)]];

    /// The own (field, wire) pairs of the official states (OBSERVED: every state of the dv and tf
    /// entry bodies and the hub goldens', read with [`reader`]; wires as it names them).
    const OFFICIAL: &[(&str, Signature)] = &[
        ("activeui", &[&[(0, 4)]]),
        ("adventurecompleted", &[&[(0, 31), (1, 0), (2, 0), (3, 31)]]),
        (
            "craftingcomplete",
            &[&[(0, 31), (1, 31), (2, 0), (3, 0), (4, 31), (5, 0)]],
        ),
        (
            "interacted",
            &[&[
                (0, 31),
                (1, 31),
                (2, 23),
                (3, 0),
                (4, 0),
                (5, 31),
                (6, 31),
                (7, 0),
            ]],
        ),
        (
            "itemacquired",
            &[&[
                (0, 31),
                (1, 0),
                (2, 0),
                (3, 31),
                (4, 0),
                (5, 23),
                (6, 31),
                (7, 31),
                (8, 0),
                (9, 0),
                (10, 0),
            ]],
        ),
        (
            "itemconsumed",
            &[&[(0, 31), (1, 0), (2, 0), (3, 31), (4, 23)]],
        ),
        ("metric", &[&[(0, 0), (1, 0), (2, 0)]]),
        (
            "npckilled",
            &[&[
                (0, 31),
                (1, 0),
                (2, 0),
                (3, 31),
                (4, 0),
                (5, 23),
                (6, 0),
                (7, 55),
            ]],
        ),
        ("objectivesetall", &[&[(0, 63)], &[(0, 0)]]),
        ("objectivesetany", &[&[(0, 63)]]),
        ("quest", &[&[(0, 31), (1, 23), (2, 0), (3, 0)]]),
        ("requestworld", &[&[(0, 4), (1, 0), (2, 4)]]),
        ("trigger", &[&[(0, 31), (1, 0), (2, 0), (3, 23)]]),
    ];

    /// The types whose card counts the state's base f2, of 1, whatever the definition's count
    /// (FACT 103-457: their status classes' slot 10 is the base's `FUN_140708400` and slot 11
    /// returns 1), so a state has no progress of theirs to say ([`progress_field`]).
    const BASE_COUNTED: &[&str] = &[
        "activeui",
        "classlevel",
        "classprestigelevel",
        "emailoptinstatus",
        "equipped",
        "mastery",
        "mounttype",
        "professionrank",
        "quickslotmode",
        "requestworld",
        "stattotal",
        "subclassequipped",
        "upgradepath",
    ];

    /// Each form of `activity`'s state read in order through one client model: its entry, a step,
    /// a hide and a show, its completion, an accept again and its removal; its entry's status.
    fn every_form(activity: &Activity) -> Result<Status, String> {
        let objective = &activity.objective;
        let definition = shown(objective);
        let mut held = Held {
            id: activity.id.clone(),
            category: activity.category,
            source: 9,
            started: 1_792_000_000_000,
            ends: Some(1_792_000_100_000),
            progress: 1,
            ..Held::default()
        };
        held.parts = (objective.any.iter())
            .map(|(name, _)| (name.clone(), 1))
            .collect();
        let mut adventurer = Adventurer::new(1_792_000_000_000);
        adventurer.held.push(held.clone());
        let mut client = Model::new();
        let entry = client.read(&body(&adventurer, &[(&held, definition)], &[]));
        let entry = entry.map_err(|broken| format!("entry: {broken}"))?;
        let status = entry
            .entries(6)
            .iter()
            .find_map(reader::Entry::status)
            .cloned();
        let status = status.ok_or("entry: no state")?;
        held.progress = 2;
        let mut forms = vec![(
            "step",
            stepped(1, (&held, definition), 1).map(|s| body_of(&s)),
        )];
        forms.push((
            "hide",
            Some(body_of(&hidden(1, &held.id, definition, true, 1))),
        ));
        forms.push((
            "show",
            Some(body_of(&hidden(1, &held.id, definition, false, 1))),
        ));
        let done = completed_delta(&Completed {
            id: &held.id,
            definition,
            goal: objective.count,
            ms: 7,
            held_count: 1,
            done_count: 1,
            counted: Some((&adventurer.today, 1)),
            next: None,
            tracked: Some(""),
        });
        forms.push(("completion", Some(done)));
        forms.push((
            "accept",
            Some(accepted_delta((&held, definition), 1, Some(0))),
        ));
        forms.push(("removal", Some(body_of(&removed(1, &[&held.id], 0, true)))));
        for (form, bytes) in forms {
            let Some(bytes) = bytes else { continue };
            client
                .read(&bytes)
                .map_err(|broken| format!("{form}: {broken}"))?;
        }
        if !client.held().is_empty() {
            return Err("still held after its removal".into());
        }
        Ok(status)
    }

    /// With `TRV_INSTALL`: every activity of the install reads whole through the client's model in
    /// every form, its state with as many sections as its class has, its own (field, wire) pairs
    /// the official's where the captures hold its type (a field the definition leaves out is left
    /// out); and one body of every activity held, the steps of every thread trvd runs among them,
    /// reads whole with every state in it.
    #[test]
    fn every_install_objective_reads_whole_in_every_form() {
        let Some(install) = install() else {
            return;
        };
        let threads = ThreadData::builtin();
        let book = threads.with_made_threads(Activities::load(&install).unwrap());
        let mut broken = Vec::new();
        for activity in book.by_id.values() {
            let kind = activity.objective.kind_folded();
            // F13: what counts past 1 says its progress, or the client counts it itself.
            let told = progress_field(&kind).is_some()
                || is_set(&kind)
                || kind == "metric"
                || BASE_COUNTED.contains(&kind.as_str())
                || reader::sections(&kind) == Some(1);
            if activity.objective.count > 1 && !told {
                broken.push(format!(
                    "{} ({kind}): no progress of {}",
                    activity.id, activity.objective.count
                ));
            }
            let status = match every_form(activity) {
                Ok(status) => status,
                Err(why) => {
                    broken.push(format!("{} ({kind}): {why}", activity.id));
                    continue;
                }
            };
            let count = reader::sections(&kind);
            if count.is_some_and(|count| status.sections.len() != count || status.inferred) {
                let sections = status.sections.len();
                broken.push(format!("{}: {sections} sections", activity.id));
            }
            let Some((_, official)) = OFFICIAL.iter().find(|(of, _)| *of == kind) else {
                continue;
            };
            let ours = status.own_signature();
            let fits = ours.len() == official.len()
                && ours.iter().zip(official.iter()).all(|(ours, official)| {
                    let mut official = official.iter();
                    ours.iter().all(|pair| official.any(|of| of == pair))
                });
            if !fits {
                broken.push(format!("{} ({kind}): own {ours:?}", activity.id));
            }
        }
        assert!(
            broken.is_empty(),
            "{} broken: {:#?}",
            broken.len(),
            &broken[..broken.len().min(20)]
        );

        let mut adventurer = Adventurer::new(1_792_000_000_000);
        for activity in book.by_id.values() {
            adventurer.held.push(Held {
                id: activity.id.clone(),
                category: activity.category,
                ..Held::default()
            });
        }
        let held: Vec<(&Held, Definition<'_>)> = (adventurer.held.iter())
            .map(|held| {
                let objective = &book.get(&held.id).unwrap().objective;
                let hidden = threads.hides(&book, &held.id);
                (held, Definition { objective, hidden })
            })
            .collect();
        let read = Model::new().read(&body(&adventurer, &held, &[])).unwrap();
        let entries = read.entries(6).iter().filter(|e| e.status().is_some());
        assert_eq!(entries.count(), book.by_id.len());
        // Every step of a thread trvd runs that the book defines (the install lists one it does
        // not: `expertise_gems_47`, which nothing can hold).
        let run: Vec<&String> = (book.threads.iter())
            .filter(|(thread, _)| threads.runs(thread))
            .flat_map(|(_, steps)| steps)
            .filter(|step| book.get(step).is_some())
            .collect();
        let entries = read.entries(6);
        assert!(
            run.iter()
                .all(|step| entries.iter().any(|e| e.key.eq_ignore_ascii_case(step)))
        );
        eprintln!(
            "{} activities, {} run-thread steps: whole",
            book.by_id.len(),
            run.len()
        );
    }

    /// The `*.redacted.session.jsonl` files under each path `TRV_QUEST_CAPTURES` names.
    fn sessions() -> Option<Vec<std::path::PathBuf>> {
        let Some(paths) = std::env::var_os("TRV_QUEST_CAPTURES") else {
            eprintln!("TRV_QUEST_CAPTURES is not set: skipped");
            return None;
        };
        let mut found = Vec::new();
        let mut open: Vec<std::path::PathBuf> = std::env::split_paths(&paths).collect();
        while let Some(path) = open.pop() {
            if path.is_dir() {
                let entries = std::fs::read_dir(&path).into_iter().flatten().flatten();
                open.extend(entries.map(|entry| entry.path()));
            } else if path.to_string_lossy().ends_with(".redacted.session.jsonl") {
                found.push(path);
            }
        }
        found.sort();
        Some(found)
    }

    /// With `TRV_QUEST_CAPTURES` (files or folders of redacted sessions): the client's model reads
    /// every official 0x23A whole, each entry's (`WorldLocalPlayerLoaded`) and each delta to the
    /// own entity after it (`WorldEntityUpdate`). Prints counts and type names alone.
    #[test]
    fn the_model_reads_every_official_body_and_delta_whole() {
        use base64ct::Encoding;
        use libretrv_codec::Message;
        use std::collections::BTreeMap;
        use std::io::BufRead;

        let Some(files) = sessions() else {
            return;
        };
        let entered = crate::protocol::messages::WorldLocalPlayerLoaded::TYPE_ID;
        let updated = crate::protocol::messages::WorldEntityUpdate::TYPE_ID;
        let (mut bodies, mut deltas, mut inferred) = (0, 0, 0);
        let mut kinds = BTreeMap::<String, usize>::new();
        let mut broken = Vec::new();
        for file in &files {
            let name = file.file_name().unwrap().to_string_lossy().into_owned();
            let mut players: BTreeMap<i64, (u64, Model)> = BTreeMap::new();
            let lines = std::io::BufReader::new(std::fs::File::open(file).unwrap()).lines();
            for line in lines.map_while(Result::ok) {
                if !line.contains("\"frame\"") || !line.contains("\"s2c\"") {
                    continue;
                }
                let Ok(frame) = serde_json::from_str::<serde_json::Value>(&line) else {
                    continue;
                };
                if frame["type"] != "frame" || frame["dir"] != "s2c" {
                    continue;
                }
                let conn = frame["conn"].as_i64().unwrap_or_default();
                let payload = frame["payload"].as_str().unwrap_or_default();
                let Ok(payload) = base64ct::Base64::decode_vec(payload) else {
                    continue;
                };
                for split in libretrv_codec::split_messages(payload) {
                    let Ok(message) = split.message else { continue };
                    let int = |n| message.field(n).and_then(|f| f.value.as_int());
                    let bytes = |n| message.field(n).and_then(|f| f.value.as_bytes());
                    let (list, entry) = if message.type_id == entered {
                        // The entity: its kind byte, its id, its length, its components.
                        let Some(entity) = bytes(2) else { continue };
                        let mut at = 1;
                        for _ in 0..2 {
                            let rest = entity.get(at..).unwrap_or_default();
                            at += libretrv_content::varint::read_uleb(rest).map_or(0, |(_, n)| n);
                        }
                        let own = u64::try_from(int(0).unwrap_or_default()).unwrap_or_default();
                        players.insert(conn, (own, Model::new()));
                        (entity.get(at..).unwrap_or_default().to_vec(), true)
                    } else if message.type_id == updated {
                        let own = players.get(&conn).map(|(own, _)| i128::from(*own));
                        if own.is_none() || int(0) != own {
                            continue;
                        }
                        (bytes(1).map(|b| b.to_vec()).unwrap_or_default(), false)
                    } else {
                        continue;
                    };
                    let Some((_, client)) = players.get_mut(&conn) else {
                        continue;
                    };
                    let found =
                        crate::protocol::delves::full::components(&list).unwrap_or_default();
                    for (_, bytes) in found.iter().filter(|(of, _)| *of == OBJECTIVES_COMPONENT) {
                        match client.read(bytes) {
                            Ok(read) => {
                                if entry {
                                    bodies += 1;
                                } else {
                                    deltas += 1;
                                }
                                for status in read.entries(6).iter().filter_map(|e| e.status()) {
                                    inferred += usize::from(status.inferred);
                                    let kind = status.kind.clone().unwrap_or_default();
                                    if !kind.bytes().all(|b| b == b'x') {
                                        *kinds.entry(kind.to_ascii_lowercase()).or_default() += 1;
                                    }
                                }
                            }
                            Err(why) => broken.push(format!("{name} conn {conn}: {why}")),
                        }
                    }
                }
            }
        }
        eprintln!(
            "{} sessions: {bodies} bodies, {deltas} deltas whole; {inferred} states of redacted \
             classes; types {kinds:?}",
            files.len()
        );
        assert!(broken.is_empty(), "{broken:#?}");
        assert!(bodies > 0, "no entry body in the captures");
    }
}

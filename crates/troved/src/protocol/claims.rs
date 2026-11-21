//! The Claims window (rewards design sections 2.1 and 2.6): 0x2E8 f0 holds each claim by its
//! `seq`, a `polymorphicobject` of f0 its class in lower case and f1 the claim, base section first
//! (FACT, `FUN_1401910d0`; OBSERVED form); a change names its base fields in f1's first section.

use trove_codec::{RawMessage, Secret};
use trove_content::tables::Claim;
use trove_entity::{
    Body, BuildError, Delta, Obj, ObjectBuilder, ObjectView, Schema, UpdateBuilder, Val,
};
use trove_store::ClaimRow;
use trove_store::claims::CLAIMED;

use super::entities::entity_update;
use super::events::net_event_message;
use crate::world::net_event::{
    CLAIM_ALL_COMPLETED, CLAIM_FAILED, CLAIM_SUCCEEDED, CLAIMS_COMPONENT_ID, CLAIMS_SEEN_COMPLETED,
    Param,
};

/// The own entity's claims (FACT, component 0x2E8, index 372).
pub const CLAIMS_COMPONENT: u64 = 0x2e8;

/// A timepoint `{0: Unix ms}` (OBSERVED, the claims' f9).
fn time(ms: i64) -> Val {
    Val::Obj(Obj::new().with(0, Val::I64(ms)))
}

/// The 0x2E8 element of `row`, a claim of `template`: the template's object with f1 its id, f2
/// its state, f8 its expiry, f9 when it was given, f10 the template's key, f11 the template's for
/// a Claimed one and false for a waiting one (so the client's toast shows), f13 whether it was
/// seen and f4 the row's own text when its `adhoc` holds `{"text": [...]}`, with its class. `None`
/// when the template has no object, or its object does not read against its class without a note
/// or fit the 0x2E8 body (the design's guard).
#[must_use]
pub fn claim_element(row: &ClaimRow, key: &str, template: &Claim) -> Option<(&'static str, Val)> {
    if template.object.is_empty() {
        return None;
    }
    let (class, _) = Schema::get().polymorphic_class(&template.kind)?;
    let view = ObjectView::parse(class, &template.object).ok()?;
    let mut claim = view.notes().is_empty().then(|| view.to_obj())??;
    claim.put(0, 1, Val::Str(row.id.clone()));
    claim.put(0, 2, Val::Int(row.state));
    if let Some(expires) = row.expires_at {
        claim.put(0, 8, time(expires));
    }
    claim.put(0, 9, time(row.given_at));
    claim.put(0, 10, Val::Str(key.to_owned()));
    claim.put(0, 11, Val::Bool(row.state == CLAIMED && template.auto));
    claim.put(0, 13, Val::Bool(row.seen));
    let text = row
        .adhoc
        .as_ref()
        .and_then(|adhoc| adhoc.get("text")?.as_array());
    if let Some(text) = text {
        let text = text
            .iter()
            .filter_map(|part| Some(Val::Str(part.as_str()?.to_owned())));
        claim.put(0, 4, Val::List(text.collect()));
    }
    let element = Obj::new().with(0, Val::Str(class.to_owned()));
    let element = Val::Obj(element.with(1, Val::Obj(claim)));
    claims_body(&[(0, element.clone())]).ok()?;
    Some((class, element))
}

/// The own entity's 0x2E8 listing `claims`, each `(seq, element)` ([`claim_element`]).
///
/// # Errors
///
/// [`BuildError`] when an element does not fit the client's class, a bug here.
pub fn claims_body(claims: &[(u64, Val)]) -> Result<Body, BuildError> {
    let mut body = Body::new(CLAIMS_COMPONENT)?;
    body.set(0, Val::Map(claims.to_vec()))?;
    Ok(body)
}

/// An ad-hoc claim of `row` (design section 2.1): a `claimprefab` of `items`, its text `text`,
/// with the base fields [`claim_element`] sets, f11 whether it was claimed; `None` when it does
/// not fit the class.
#[must_use]
pub fn adhoc_element(row: &ClaimRow, items: &[(String, u32)], text: &str) -> Option<Val> {
    let mut claim = ObjectBuilder::new(ADHOC_CLASS).ok()?;
    let stacks = items.iter().map(|(item, count)| {
        let stack = Obj::new().with(0, Val::Str(item.clone()));
        Val::Obj(stack.with(1, Val::Int(i64::from(*count))))
    });
    claim.set_in(1, 0, Val::List(stacks.collect())).ok()?;
    let text = Val::List(vec![Val::Str(text.to_owned())]);
    let base = [
        (1, Val::Str(row.id.clone())),
        (2, Val::Int(row.state)),
        (4, text),
    ];
    let base = base.into_iter().chain([
        (9, time(row.given_at)),
        (11, Val::Bool(row.state == CLAIMED)),
        (13, Val::Bool(row.seen)),
    ]);
    for (num, value) in base {
        claim.set_in(0, num, value).ok()?;
    }
    let element = Obj::new().with(0, Val::Str(ADHOC_CLASS.to_owned()));
    let element = Val::Obj(element.with(1, claim.into_val()));
    claims_body(&[(0, element.clone())]).ok()?;
    Some(element)
}

/// The ends of the `$AdHocClaim_` texts of an admin's gift (FACT texts; INFERRED use).
pub const GIFT_TEXTS: [&str; 6] = [
    "GiftFromTrove",
    "ThankYouForYourPatience",
    "ApologyForTheBugs",
    "Enjoy",
    "GiftFromOperationsTeam",
    "SpecialCampaignItem",
];

/// The text of a purchase's receipt (OBSERVED).
pub const PURCHASE_TEXT: &str = "$Claims_PurchaseDescription";

/// The class of an ad-hoc claim (OBSERVED).
pub const ADHOC_CLASS: &str = "claimprefab";

/// A claim's change: its `seq`, its class and the base fields set.
pub type ClaimChange<'a> = (u64, &'a str, Vec<(u64, Val)>);

/// The own entity's update of its 0x2E8 map of `count`, as [`claims_delta`] changes it.
///
/// # Errors
///
/// [`BuildError`] when a class is not the schema's, a bug here.
pub fn claims_update(
    own: u64,
    added: &[(u64, Val)],
    changed: &[ClaimChange<'_>],
    count: u64,
) -> Result<RawMessage, BuildError> {
    Ok(delta_update(own, &claims_delta(added, changed, count)?))
}

/// The own entity's update of the 0x2E8 `delta` ([`claims_delta`]).
#[must_use]
pub fn delta_update(own: u64, delta: &Delta) -> RawMessage {
    let mut run = UpdateBuilder::new();
    run.push_delta(delta);
    entity_update(own, &[run.bytes()])
}

/// The delta of a 0x2E8 map of `count`: each `(seq, element)` of `added` added, then each
/// `(seq, class, fields)` of `changed` with its base `fields` set, in f1's first section (design
/// section 2.6).
///
/// # Errors
///
/// [`BuildError`] when a class is not the schema's, a bug here.
pub fn claims_delta(
    added: &[(u64, Val)],
    changed: &[ClaimChange<'_>],
    count: u64,
) -> Result<Delta, BuildError> {
    let mut delta = Delta::new(CLAIMS_COMPONENT)?;
    for (seq, element) in added {
        delta.insert_entry(0, *seq, element.clone())?;
    }
    for (seq, class, fields) in changed {
        let mut claim = ObjectBuilder::new(class)?;
        for (num, value) in fields {
            claim.set_in(0, *num, value.clone())?;
        }
        let mut element = ObjectBuilder::new(trove_entity::POLYMORPHIC)?;
        element.set(1, claim.into_val())?;
        delta.patch_entry(0, *seq, element.into_val())?;
    }
    delta.map_count(0, count)?;
    Ok(delta)
}

/// The answers to `looks` of the window's `ClientSeenAll`: as many `ClaimsSeenCompleted ()`,
/// then, when `seen` names any, the own entity's update setting f13 on each `(seq, class)` of a
/// map of `count` (OBSERVED: all in one frame, one delta for every unseen claim).
///
/// # Errors
///
/// [`BuildError`] when a class is not the schema's, a bug here.
pub fn seen_answer(
    own: u64,
    looks: u64,
    seen: &[(u64, &str)],
    count: u64,
) -> Result<Vec<RawMessage>, BuildError> {
    let done = net_event_message(own, CLAIMS_SEEN_COMPLETED, &[], CLAIMS_COMPONENT_ID);
    let mut frame = vec![done; usize::try_from(looks).unwrap_or_default()];
    if !seen.is_empty() {
        let seen = seen
            .iter()
            .map(|&(seq, class)| (seq, class, vec![(13, Val::Bool(true))]));
        frame.push(claims_update(own, &[], &seen.collect::<Vec<_>>(), count)?);
    }
    Ok(frame)
}

/// `ClaimSucceeded (id)`, or `ClaimFailed (id, code)` with a `code` (FACT: 1 "requires 2 or more
/// empty inventory slots", the others "inventory full"; design section 3.3).
#[must_use]
pub fn claim_answer(own: u64, id: &str, failed: Option<i64>) -> RawMessage {
    let id = Param::Text(Secret::new(id.as_bytes().to_vec()));
    match failed {
        None => net_event_message(own, CLAIM_SUCCEEDED, &[id], CLAIMS_COMPONENT_ID),
        Some(code) => {
            let params = [id, Param::Int(code)];
            net_event_message(own, CLAIM_FAILED, &params, CLAIMS_COMPONENT_ID)
        }
    }
}

/// `ClaimAllCompleted (claimed ids, failed ids, codes)` (FACT, `FUN_1402155c0`).
#[must_use]
pub fn claim_all_answer(own: u64, claimed: &[String], failed: &[(String, i64)]) -> RawMessage {
    let text = |id: &String| Param::Text(Secret::new(id.as_bytes().to_vec()));
    let params = [
        Param::List(claimed.iter().map(text).collect()),
        Param::List(failed.iter().map(|(id, _)| text(id)).collect()),
        Param::List(failed.iter().map(|&(_, code)| Param::Int(code)).collect()),
    ];
    net_event_message(own, CLAIM_ALL_COMPLETED, &params, CLAIMS_COMPONENT_ID)
}

/// A fresh claim id, 36 characters in UUID version 1 form of the time `now_ms`, its clock sequence
/// and node random, the node's multicast bit set (RFC 4122 section 4.5; design section 2.1).
#[must_use]
pub fn claim_id(now_ms: i64) -> String {
    // 100 ns since 1582-10-15.
    let ticks = u64::try_from(now_ms).unwrap_or_default() * 10_000 + 0x01b2_1dd2_1381_4000;
    let mut random = [0_u8; 8];
    if getrandom::fill(&mut random).is_err() {
        random = now_ms.to_le_bytes();
    }
    let random = u64::from_le_bytes(random);
    let (low, mid, high) = (
        ticks & 0xffff_ffff,
        (ticks >> 32) & 0xffff,
        (ticks >> 48) & 0x0fff,
    );
    let sequence = (random & 0x3fff) | 0x8000;
    let node = ((random >> 16) & 0xffff_ffff_ffff) | 0x0100_0000_0000;
    format!(
        "{low:08x}-{mid:04x}-{:04x}-{sequence:04x}-{node:012x}",
        high | 0x1000
    )
}

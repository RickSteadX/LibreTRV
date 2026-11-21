//! A player's Claims window (rewards design section 3): the claims it lists at its entry
//! ([`WorldHost::listed_claims`]), the answer to its look at them ([`WorldHost::claims_seen`]),
//! its CLAIM and CLAIM ALL ([`WorldHost::claim`], [`WorldHost::claim_all`]), an admin's gift
//! ([`WorldHost::give_gift`]) and a reward of play, paid or waiting ([`WorldHost::give_claim`]).

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};
use tracing::{debug, warn};
use trove_codec::RawMessage;
use trove_entity::{Delta, Val};
use trove_store::claims::{CLAIMED, CLAIMS_KEPT, EXPIRED, UNCLAIMED};
use trove_store::{AccountId, Actor, ClaimRow, ClaimWrite, Store, StoreError};
use trove_world::SessionId;

use super::wallet::GiveError;
use super::{Delivery, WorldHost};
use crate::protocol;
use crate::world::content::{Claiming, Cost, GRANT_ITEM, Product, PurchaseRefusal, RewardsData};

/// An ad-hoc claim's items and text, its row's `adhoc` (design section 2.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AdHoc {
    pub(crate) items: Vec<(String, u32)>,
    pub(crate) text: String,
}

/// What an admin gives (design section 2.7).
pub(crate) enum Gift {
    /// A template's claim, by its key.
    Template(String),
    /// An ad-hoc claim.
    AdHoc(AdHoc),
}

/// Why [`WorldHost::give_gift`] gave nothing.
#[derive(Debug, thiserror::Error)]
pub(crate) enum GiftRefusal {
    /// No template of the key.
    #[error("no claim template of that key")]
    NoTemplate,
    /// A template whose requirement level the window would hide it by (FACT f12).
    #[error("the window hides that template behind its requirement")]
    Hidden,
    /// A claim that does not fit the client's class (the design's guard).
    #[error("that claim does not fit the client's class")]
    Guarded,
    /// An ad-hoc item the game does not have.
    #[error("the game has no item with that prefab")]
    NoItem,
    /// The store failed.
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// A new claim given at `now`: waiting, unseen and shown.
pub(super) fn new_row(now: i64) -> ClaimRow {
    ClaimRow {
        id: protocol::claim_id(now),
        shown: true,
        given_at: now,
        ..ClaimRow::default()
    }
}

/// A reward of play's claims ([`WorldHost::give_claim_with`]): those of `keys` as `claiming` gives
/// them, each row's text `text` in place of its template's when given.
pub(crate) struct Reward<'a> {
    pub(crate) keys: &'a [String],
    pub(crate) claiming: Claiming,
    pub(crate) text: Option<&'a [String]>,
}

/// What [`WorldHost::give_claim`] gave, for its caller's frame (design section 2.6).
pub(crate) struct Gave {
    /// The goods' own update.
    pub(crate) update: Option<RawMessage>,
    /// The 0x2E8 delta adding its claims to the window of its player in a world.
    pub(crate) added: Option<Delta>,
}

/// What claiming changed, for its one frame: the goods' own updates and the claims set.
#[derive(Default)]
struct Taken {
    goods: Vec<trove_codec::RawMessage>,
    rows: Vec<ClaimRow>,
}

/// A claim a player's window lists: its key in 0x2E8 f0 (its `seq`), its class, whether it was
/// seen, and its element.
pub(super) struct Listed {
    pub(super) key: u64,
    class: &'static str,
    seen: bool,
    pub(super) element: Val,
}

impl WorldHost {
    /// What `account`'s window lists at an entry whose login began at `started` (design section
    /// 3.1): its waiting claims, oldest first, then those claimed since the login began, newest
    /// first, at most [`CLAIMS_KEPT`] in all, each shown and of a template that reads against its
    /// class. The login's start is taken to the registry's clock, on which receipts were given.
    pub(super) fn listed_claims(
        &self,
        store: &mut Store,
        account: AccountId,
        started: Option<SystemTime>,
    ) -> Vec<Listed> {
        let now = self.registry.wall_ms(Instant::now());
        let since = started.and_then(|started| started.elapsed().ok());
        let login_ms =
            now - since.map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(now));
        if let Err(error) = store.claims().expire(account, now) {
            warn!(%error, "a player's ended claims did not expire");
        }
        let rows = store.claims().list(account).unwrap_or_else(|error| {
            warn!(%error, "a player's claims did not read; its window lists none");
            Vec::new()
        });
        let waiting = rows.iter().filter(|row| row.state == UNCLAIMED);
        let receipts = rows.iter().rev();
        let receipts = receipts.filter(|row| row.state == CLAIMED && row.given_at >= login_ms);
        let listed = waiting
            .chain(receipts)
            .filter(|row| row.shown)
            .filter_map(|row| self.listed(row));
        listed.take(CLAIMS_KEPT).collect()
    }

    /// `session`'s window looked at its claims `looks` times in one burst (`ClientSeenAll`, design
    /// section 3.2): the unseen claims it lists are marked seen in one write, and the client gets
    /// as many `ClaimsSeenCompleted`, then one delta setting f13 on those, in one frame.
    ///
    /// # Errors
    ///
    /// [`StoreError`] when the store fails; nothing changed or answered then.
    pub(crate) fn claims_seen(
        &mut self,
        store: &mut Store,
        session: SessionId,
        looks: u64,
    ) -> Result<(), StoreError> {
        let Some(member) = self.members.get_mut(&session) else {
            return Ok(());
        };
        let count = u64::try_from(member.claims.len()).unwrap_or_default();
        let unseen = member.claims.iter().filter(|claim| !claim.seen);
        let seqs = unseen.filter_map(|claim| i64::try_from(claim.key).ok());
        let seqs: Vec<i64> = seqs.collect();
        if !seqs.is_empty() {
            store.claims().see(member.account, &seqs)?;
        }
        let unseen = member.claims.iter_mut().filter(|claim| !claim.seen);
        let mut seen: Vec<(u64, &str)> = unseen
            .map(|claim| {
                claim.seen = true;
                (claim.key, claim.class)
            })
            .collect();
        seen.sort_unstable();
        let answer = protocol::seen_answer(member.entity.0, looks, &seen, count);
        match answer {
            Ok(frame) => self.deliver_frame(session, frame, Delivery::Reliable),
            Err(error) => warn!(%error, "the claims' seen answer could not be built"),
        }
        Ok(())
    }
}

impl WorldHost {
    /// `row` as its window lists it; `None`, logged, when it does not fit its class.
    pub(super) fn listed(&self, row: &ClaimRow) -> Option<Listed> {
        let templates = &self.registry.content().claims;
        let built = match (&row.template, &row.adhoc) {
            (Some(key), _) => protocol::claim_element(row, key, templates.get(key)?),
            (None, Some(adhoc)) => serde_json::from_value::<AdHoc>(adhoc.clone())
                .ok()
                .and_then(|adhoc| protocol::adhoc_element(row, &adhoc.items, &adhoc.text))
                .map(|element| (protocol::ADHOC_CLASS, element)),
            (None, None) => None,
        };
        let Some((class, element)) = built else {
            let template = row.template.as_deref().unwrap_or("ad-hoc");
            warn!(template, "a claim does not fit its class; not listed");
            return None;
        };
        Some(Listed {
            key: u64::try_from(row.seq).ok()?,
            class,
            seen: row.seen,
            element,
        })
    }

    /// A new waiting claim of the template `key` given at `now`, its expiry the template's
    /// (design section 3.5); `None` without the template.
    pub(super) fn waiting(&self, key: &str, now: i64) -> Option<ClaimRow> {
        let template = self.registry.content().claims.get(key)?;
        let expires_at = match (template.expires_in, template.expiry) {
            (seconds, _) if seconds > 0 => Some(now + seconds * 1000),
            (0, kind @ (1 | 2)) => trove_world::crafting::next_reset(kind, now),
            _ => None,
        };
        Some(ClaimRow {
            template: Some(key.to_owned()),
            expires_at,
            ..new_row(now)
        })
    }

    /// A reward of play to `account` (design section 2.2): the claims of `keys` as `claiming`
    /// gives them, a row for each it gives whole. When any template pays at once (f11) they are
    /// paid in one commit with their rows Claimed and `marks`; when none does, or the items do not
    /// fit, the rows wait, with `marks`; when it gives nothing, the rows are Claimed with `marks`.
    /// A row that does not fit its class is kept from the window. The caller tells [`Gave`].
    ///
    /// # Errors
    ///
    /// [`GiveError::Refused`] for any refusal but no room; nothing commits then.
    pub(crate) fn give_claim(
        &mut self,
        store: &mut Store,
        account: AccountId,
        keys: &[String],
        claiming: Claiming,
        marks: &[(&str, &serde_json::Value)],
    ) -> Result<Gave, GiveError> {
        let reward = Reward {
            keys,
            claiming,
            text: None,
        };
        self.give_claim_with(store, account, reward, marks)
    }

    /// [`WorldHost::give_claim`] of `reward`, a row's text kept in its `adhoc` as
    /// `{"text": [...]}` (design section 2.5).
    ///
    /// # Errors
    ///
    /// As [`WorldHost::give_claim`].
    pub(crate) fn give_claim_with(
        &mut self,
        store: &mut Store,
        account: AccountId,
        reward: Reward<'_>,
        marks: &[(&str, &serde_json::Value)],
    ) -> Result<Gave, GiveError> {
        let Reward {
            keys,
            claiming,
            text,
        } = reward;
        let refused = GiveError::Refused(PurchaseRefusal::NotAllowed);
        let catalog = self.catalog.clone().ok_or(refused)?;
        let content = Arc::clone(self.registry.content());
        let now = self.registry.wall_ms(Instant::now());
        let gives =
            |key, claiming| catalog.claimed(&content.claims, std::slice::from_ref(key), claiming);
        let whole = keys
            .iter()
            .filter(|key| gives(*key, claiming) == gives(*key, Claiming::Items));
        let mut rows: Vec<ClaimRow> = whole.filter_map(|key| self.waiting(key, now)).collect();
        if rows.len() < keys.len() {
            debug!("a reward's claims not given whole leave no receipt");
        }
        for row in &mut rows {
            row.adhoc = text.map(|text| serde_json::json!({ "text": text }));
            row.shown = self.listed(row).is_some();
        }
        let mut templates = keys.iter().filter_map(|key| content.claims.get(key));
        let waits = !rows.is_empty() && !templates.any(|template| template.auto);
        if !waits {
            let mut paid = rows.clone();
            paid.iter_mut()
                .for_each(|row| (row.state, row.expires_at) = (CLAIMED, None));
            let writes: Vec<ClaimWrite<'_>> = paid.iter().map(ClaimWrite::Add).collect();
            let product = catalog.claimed(&content.claims, keys, claiming);
            match self.grant_inner(store, account, &product, Cost::Claim, marks, &writes) {
                Ok(given) => {
                    let added = self.list_new(store, account, paid);
                    let update = given.update;
                    return Ok(Gave { update, added });
                }
                Err(GiveError::NoRoom) => {}
                Err(GiveError::Refused(PurchaseRefusal::AlreadyOwn)) => rows = paid,
                Err(error) => {
                    warn!(?error, "a reward not given");
                    return Err(error);
                }
            }
        }
        let seqs = store.claims().add_marked(account, &rows, marks, (&[], &[]));
        let seqs = seqs.inspect_err(|error| warn!(%error, "a reward's claims not stored"));
        let seqs = seqs.map_err(|_| refused)?;
        for (row, seq) in rows.iter_mut().zip(seqs) {
            row.seq = seq;
        }
        let added = self.list_new(store, account, rows);
        Ok(Gave {
            update: None,
            added,
        })
    }

    /// Tells `account`'s player in a world `gave` in one frame: the goods' update, then its claims.
    pub(super) fn tell_gave(&mut self, account: AccountId, gave: Gave) {
        let session = self.session_of_account(account);
        let own = session.and_then(|session| Some(self.members.get(&session)?.entity.0));
        let added = gave.added.zip(own);
        let added = added.map(|(delta, own)| protocol::delta_update(own, &delta));
        let frame: Vec<RawMessage> = gave.update.into_iter().chain(added).collect();
        if let Some(session) = session.filter(|_| !frame.is_empty()) {
            self.deliver_frame(session, frame, Delivery::Reliable);
        }
    }

    /// Lists `rows`, new claims of `account`, in the window of its player in a world, a row with
    /// no `seq` read back by its id; the delta adding those it lists, `None` for none.
    pub(super) fn list_new(
        &mut self,
        store: &mut Store,
        account: AccountId,
        rows: Vec<ClaimRow>,
    ) -> Option<Delta> {
        let session = self.session_of_account(account);
        let session = session.filter(|session| self.registry.world_of(*session).is_some())?;
        let mut added = Vec::new();
        for row in rows.into_iter().filter(|row| row.shown) {
            let row = match row.seq {
                0 => store.claims().get(account, &row.id).ok().flatten(),
                _ => Some(row),
            };
            let Some(listed) = row.and_then(|row| self.listed(&row)) else {
                continue;
            };
            added.push((listed.key, listed.element.clone()));
            self.members.get_mut(&session)?.claims.push(listed);
        }
        let count = u64::try_from(self.members.get(&session)?.claims.len()).unwrap_or_default();
        let delta = protocol::claims_delta(&added, &[], count);
        let delta = delta.inspect_err(|error| warn!(%error, "new claims could not be told"));
        delta.ok().filter(|_| !added.is_empty())
    }

    /// Pays `account`'s hidden waiting claims, oldest first, while they fit (design section 2.1),
    /// each set Claimed in the commit that gives it; none is listed. Returns their goods' updates,
    /// and whether one is left to retry: it did not fit, or was refused.
    pub(super) fn pay_hidden(
        &mut self,
        store: &mut Store,
        account: AccountId,
    ) -> (Vec<RawMessage>, bool) {
        let now = self.registry.wall_ms(Instant::now());
        let rows = store.claims().list(account);
        let rows = rows.inspect_err(|error| warn!(%error, "hidden claims did not read"));
        let hidden = rows.unwrap_or_default().into_iter();
        let hidden = hidden.filter(|row| row.state == UNCLAIMED && !row.shown);
        let (mut goods, mut left) = (Vec::new(), false);
        for row in hidden.filter(|row| row.expires_at.is_none_or(|end| end > now)) {
            match self.pay_row(store, account, &row, Cost::Claim, now) {
                Ok(update) => goods.extend(update),
                Err(GiveError::NoRoom) => return (goods, true),
                Err(error) => {
                    warn!(?error, "a hidden claim not paid");
                    left = true;
                }
            }
        }
        (goods, left)
    }

    /// Pays `account`'s waiting claim `row` for `cost` as of `now`, set Claimed in the commit that
    /// gives its goods, or alone when it gives nothing; its goods' update.
    fn pay_row(
        &mut self,
        store: &mut Store,
        account: AccountId,
        row: &ClaimRow,
        cost: Cost,
        now: i64,
    ) -> Result<Option<RawMessage>, GiveError> {
        let refused = GiveError::Refused(PurchaseRefusal::NotAllowed);
        let product = self.claim_product(row).ok_or(refused)?;
        let write = [ClaimWrite::Set {
            id: &row.id,
            state: CLAIMED,
            at: now,
        }];
        match self.grant_inner(store, account, &product, cost, &[], &write) {
            Ok(given) => Ok(given.update),
            Err(GiveError::Refused(PurchaseRefusal::AlreadyOwn)) => {
                let set = store.claims().set_state(account, &row.id, CLAIMED, now);
                set.inspect_err(|error| warn!(%error, "a claim not set claimed"))
                    .map_err(|_| refused)?;
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    /// An admin's gift to `account` (design sections 2.7 and 3.6): a claim that waits, listed at
    /// once in the window of its player in a world, with the client's toast; whether it is in one.
    ///
    /// # Errors
    ///
    /// [`GiftRefusal`]; nothing is stored then.
    pub(crate) fn give_gift(
        &mut self,
        store: &mut Store,
        actor: Actor,
        account: AccountId,
        gift: Gift,
    ) -> Result<bool, GiftRefusal> {
        let now = self.registry.wall_ms(Instant::now());
        let (mut row, note) = match gift {
            Gift::Template(key) => {
                let row = self.waiting(&key, now).ok_or(GiftRefusal::NoTemplate)?;
                (row, key)
            }
            Gift::AdHoc(adhoc) => {
                let items = &self.registry.content().items;
                if adhoc
                    .items
                    .iter()
                    .any(|(item, _)| items.get(item).is_none())
                {
                    return Err(GiftRefusal::NoItem);
                }
                let row = ClaimRow {
                    adhoc: serde_json::to_value(&adhoc).ok(),
                    ..new_row(now)
                };
                (row, "ad-hoc".to_owned())
            }
        };
        let listed = self.listed(&row).ok_or(GiftRefusal::Guarded)?;
        let Val::Obj(element) = &listed.element else {
            return Err(GiftRefusal::Guarded);
        };
        let level = element.get(0, 1).and_then(|claim| match claim {
            Val::Obj(claim) => claim.get(0, 12).cloned(),
            _ => None,
        });
        if matches!(level, Some(Val::Int(level)) if level > 0) {
            return Err(GiftRefusal::Hidden);
        }
        row.seq = store.claims().add(account, &row)?;
        super::progress::audit_progress(store, actor, "claims.grant", account, &note);
        let session = self.session_of_account(account);
        let session = session.filter(|session| self.registry.world_of(*session).is_some());
        let Some((session, member)) =
            session.and_then(|session| Some((session, self.members.get_mut(&session)?)))
        else {
            return Ok(false);
        };
        let listed = Listed {
            key: u64::try_from(row.seq).unwrap_or_default(),
            ..listed
        };
        let added = [(listed.key, listed.element.clone())];
        member.claims.push(listed);
        let count = u64::try_from(member.claims.len()).unwrap_or_default();
        match protocol::claims_update(member.entity.0, &added, &[], count) {
            Ok(update) => self.deliver_frame(session, vec![update], Delivery::Reliable),
            Err(error) => warn!(%error, "a gift's claim could not be told"),
        }
        Ok(true)
    }

    /// `session`'s player's CLAIM of its claim `id` (design section 3.3), answered in one frame:
    /// a waiting claim its window lists is paid in the commit that sets it Claimed, then its goods'
    /// update, its change and `ClaimSucceeded`; a repeat of a Claimed one succeeds again; any
    /// other gets `ClaimFailed`, code 1 when its items need two free slots and lack them, else 0,
    /// after the change of an expired one.
    pub(crate) fn claim(&mut self, store: &mut Store, session: SessionId, id: &str) {
        let Some(account) = self.members.get(&session).map(|member| member.account) else {
            return;
        };
        let now = self.registry.wall_ms(Instant::now());
        let mut taken = Taken::default();
        self.expire_claims(store, account, now, &mut taken);
        let failed = match store.claims().get(account, id) {
            Ok(Some(row)) if row.state == CLAIMED => None,
            Ok(Some(row)) => self.take(store, session, row, now, &mut taken).err(),
            Ok(None) => Some(0),
            Err(error) => {
                warn!(%error, "a claim did not read");
                Some(0)
            }
        };
        let own = self.members.get(&session).map(|member| member.entity.0);
        let answer = own.map(|own| protocol::claim_answer(own, id, failed));
        self.tell_taken(session, taken, answer);
    }

    /// `session`'s player's CLAIM ALL (design section 3.4): its window's waiting claims, oldest
    /// first, each paid as [`WorldHost::claim`] pays it, the data's limit at a press (the rest
    /// failing with code 2), then one frame of their goods, their changes and
    /// `ClaimAllCompleted`; a press within the data's time of the last gets the empty answer.
    pub(crate) fn claim_all(&mut self, store: &mut Store, session: SessionId) {
        let limits = &RewardsData::builtin().claims;
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        let (account, own, at) = (member.account, member.entity.0, Instant::now());
        let every = Duration::from_millis(limits.claim_all_every_ms);
        if member.claimed_all.is_some_and(|last| at < last + every) {
            let empty = protocol::claim_all_answer(own, &[], &[]);
            self.deliver_frame(session, vec![empty], Delivery::Reliable);
            return;
        }
        member.claimed_all = Some(at);
        let now = self.registry.wall_ms(at);
        let mut taken = Taken::default();
        self.expire_claims(store, account, now, &mut taken);
        let rows = store.claims().list(account).unwrap_or_else(|error| {
            warn!(%error, "a player's claims did not read; none claimed");
            Vec::new()
        });
        let waiting = rows.into_iter().filter(|row| row.state == UNCLAIMED);
        let waiting = waiting.filter(|row| self.lists(session, row.seq));
        let (mut claimed, mut failed) = (Vec::new(), Vec::new());
        for (at, row) in waiting.collect::<Vec<_>>().into_iter().enumerate() {
            let id = row.id.clone();
            let paid = if at < limits.claim_all {
                self.take(store, session, row, now, &mut taken)
            } else {
                Err(2)
            };
            match paid {
                Ok(()) => claimed.push(id),
                Err(code) => failed.push((id, code)),
            }
        }
        let answer = protocol::claim_all_answer(own, &claimed, &failed);
        self.tell_taken(session, taken, Some(answer));
    }

    /// Whether `session`'s window lists the claim of `seq`.
    fn lists(&self, session: SessionId, seq: i64) -> bool {
        let member = self.members.get(&session);
        let key = u64::try_from(seq).ok();
        member.is_some_and(|member| member.claims.iter().any(|claim| Some(claim.key) == key))
    }

    /// `account`'s waiting claims that ended by `now` set Expired, kept in `taken`.
    fn expire_claims(&self, store: &mut Store, account: AccountId, now: i64, taken: &mut Taken) {
        let expired = store.claims().expire(account, now);
        let expired = expired.inspect_err(|error| warn!(%error, "claims did not expire"));
        let expired = expired.unwrap_or_default();
        if !expired.is_empty() {
            let rows = store.claims().list(account).unwrap_or_default();
            let rows = rows.into_iter().filter(|row| expired.contains(&row.seq));
            taken.rows.extend(rows);
        }
    }

    /// Pays `session`'s waiting claim `row` as of `now` (design section 3.3), kept in `taken`;
    /// else the code of its `ClaimFailed`.
    fn take(
        &mut self,
        store: &mut Store,
        session: SessionId,
        row: ClaimRow,
        now: i64,
        taken: &mut Taken,
    ) -> Result<(), i64> {
        let account = self.members.get(&session).ok_or(0)?.account;
        if row.state != UNCLAIMED || !self.lists(session, row.seq) {
            return Err(0);
        }
        match self.pay_row(store, account, &row, Cost::Claimed(session), now) {
            Ok(update) => taken.goods.extend(update),
            Err(GiveError::NoRoom) => {
                let product = self.claim_product(&row).unwrap_or_default();
                let stacks = product.grants.iter();
                let stacks = stacks.filter(|(kind, ..)| *kind == GRANT_ITEM).count();
                return Err(i64::from(stacks >= 2));
            }
            Err(GiveError::Refused(reason)) => {
                warn!(?reason, "a claim not paid");
                return Err(0);
            }
        }
        taken.rows.push(ClaimRow {
            state: CLAIMED,
            given_at: now,
            ..row
        });
        Ok(())
    }

    /// What `row` gives: its template's claim with its items, or its ad-hoc items; `None` for
    /// neither.
    fn claim_product(&self, row: &ClaimRow) -> Option<Product> {
        if let Some(key) = &row.template {
            let claims = &self.registry.content().claims;
            let catalog = self.catalog.as_deref()?;
            return Some(catalog.claimed(claims, std::slice::from_ref(key), Claiming::Items));
        }
        let adhoc: AdHoc = serde_json::from_value(row.adhoc.clone()?).ok()?;
        let grants = adhoc.items.into_iter();
        Some(Product {
            id: "ad-hoc".into(),
            grants: grants.map(|(item, n)| (GRANT_ITEM, item, n)).collect(),
            ..Product::default()
        })
    }

    /// Tells `session`'s player what claiming changed, in one frame: the goods' updates, one
    /// change of the claims `taken` set (f2, and f9 and f11 of a Claimed one), then `answer`.
    fn tell_taken(
        &mut self,
        session: SessionId,
        taken: Taken,
        answer: Option<trove_codec::RawMessage>,
    ) {
        let mut changes = Vec::new();
        for row in &taken.rows {
            let listed = self.listed(row);
            let member = self.members.get_mut(&session);
            let shown = member.and_then(|member| {
                let key = u64::try_from(row.seq).ok();
                member
                    .claims
                    .iter_mut()
                    .find(|claim| Some(claim.key) == key)
            });
            let (Some(shown), Some(listed)) = (shown, listed) else {
                continue;
            };
            shown.element = listed.element;
            let Val::Obj(element) = &shown.element else {
                continue;
            };
            let Some(Val::Obj(claim)) = element.get(0, 1) else {
                continue;
            };
            let nums: &[u64] = if row.state == EXPIRED {
                &[2]
            } else {
                &[2, 9, 11]
            };
            let fields = nums
                .iter()
                .filter_map(|&num| Some((num, claim.get(0, num)?.clone())));
            changes.push((shown.key, shown.class, fields.collect()));
        }
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let count = u64::try_from(member.claims.len()).unwrap_or_default();
        let mut frame = taken.goods;
        if !changes.is_empty() {
            match protocol::claims_update(member.entity.0, &[], &changes, count) {
                Ok(update) => frame.push(update),
                Err(error) => warn!(%error, "a claim's change could not be told"),
            }
        }
        frame.extend(answer);
        self.deliver_frame(session, frame, Delivery::Reliable);
    }
}

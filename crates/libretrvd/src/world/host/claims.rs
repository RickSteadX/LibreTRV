//! A player's Claims window: the claims it lists at its entry
//! ([`WorldHost::listed_claims`]), the answer to its look at them ([`WorldHost::claims_seen`]),
//! its CLAIM and CLAIM ALL ([`WorldHost::claim`], [`WorldHost::claim_all`]), an admin's gift
//! ([`WorldHost::give_gift`]), a redeem code's ([`WorldHost::redeem_code`]) and a reward of play,
//! paid or waiting ([`WorldHost::give_claim`]). A `ClaimTitleColor` pays its name colour
//! (`super::titles`).
//!
//! A claim whose items would put its player past a carry limit (`Registry::carry_room`) waits:
//! a reward is stored waiting, a hidden claim is left for later, and a CLAIM gets
//! `ClaimFailed (id, 3)` with the line `$Claims_ItemCapReached` in its frame (ours the code; the
//! line's key is the install's, which no client code reads, so INFERRED the server's).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use libretrv_codec::RawMessage;
use libretrv_entity::{Delta, Val};
use libretrv_store::auth::AuthRefusal;
use libretrv_store::claims::{CLAIMED, CLAIMS_KEPT, EXPIRED, UNCLAIMED};
use libretrv_store::{AccountId, Actor, ClaimRow, ClaimWrite, Store, StoreError};
use libretrv_world::SessionId;
use serde::{Deserialize, Serialize};
use tracing::{debug, warn};

use super::doublers::Doubled;
use super::wallet::GiveError;
use super::{Delivery, WorldHost};
use crate::protocol;
use crate::world::content::{Claiming, Cost, GRANT_ITEM, Product, PurchaseRefusal, RewardsData};

/// `ClaimFailed`'s code for a claim past a carry limit (ours: the client shows
/// `$Claims_InventoryFull` for every code but 1 and 2, FACT `FUN_14058b4e0`), with
/// [`ITEM_CAP_REACHED`] in the same frame.
const CAP_REACHED: i64 = 3;

/// The line that tells a claim waits for a carry limit (the install's key, module docs).
const ITEM_CAP_REACHED: &str = "$Claims_ItemCapReached";

/// An ad-hoc claim's items and text, its row's `adhoc`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AdHoc {
    pub(crate) items: Vec<(String, u32)>,
    pub(crate) text: String,
}

/// What an admin gives, and what a redeem code keeps as its claim (`{"template": key}` or
/// `{"ad_hoc": {"items": [[prefab, count]], "text": key}}`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Gift {
    /// A template's claim, by its key.
    Template(String),
    /// An ad-hoc claim.
    AdHoc(AdHoc),
}

/// Why [`WorldHost::give_gift`] gave nothing.
#[derive(Debug, thiserror::Error)]
pub(crate) enum GiftRefusal {
    #[error("no claim template of that key")]
    NoTemplate,
    /// A template whose requirement level the window would hide it by (FACT f12).
    #[error("the window hides that template behind its requirement")]
    Hidden,
    /// A claim that does not fit the client's class (ours).
    #[error("that claim does not fit the client's class")]
    Guarded,
    #[error("the game has no item with that prefab")]
    NoItem,
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Why a `/redeem` gave nothing (`crate::slash`), each with its answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RedeemRefusal {
    /// Typed within data/rewards.yaml's `codes.redeem_every_ms` of the player's last.
    TooSoon,
    /// No live redeem code reads as what was typed.
    Unknown,
    /// The account redeemed the code before.
    Redeemed,
    /// Its claim is of a template or an item the install lacks, or one the window would not list.
    NotServed,
    /// The player is in no world here, or the store failed.
    NotNow,
}

impl RedeemRefusal {
    /// Its answer (ours: the client has no redeem path, FACT, so no text of its own).
    pub(crate) fn line(self) -> &'static str {
        match self {
            Self::TooSoon => "Wait a moment before you try a code again.",
            Self::Unknown => "That code is not valid.",
            Self::Redeemed => "You have redeemed that code already.",
            Self::NotServed => "That code's reward cannot be given on this server.",
            Self::NotNow => "The code could not be redeemed now; try again later.",
        }
    }
}

/// The answer to a redeemed code (ours).
pub(crate) const REDEEMED: &str = "Code redeemed: its reward waits in your Claims window.";

/// A new claim given at `now`: waiting, unseen and shown.
pub(super) fn new_row(now: i64) -> ClaimRow {
    ClaimRow {
        id: protocol::claim_id(now),
        shown: true,
        given_at: now,
        ..ClaimRow::default()
    }
}

/// The count an item of a reward pays, from its template's count ([`Reward::adjust`]).
pub(crate) type Adjust<'a> = dyn Fn(&str, u32) -> u32 + 'a;

/// A reward of play's claims ([`WorldHost::give_claim_with`]): those of `keys` as `claiming` gives
/// them, each row's text `text` in place of its template's when given.
pub(crate) struct Reward<'a> {
    pub(crate) keys: &'a [String],
    pub(crate) claiming: Claiming,
    pub(crate) text: Option<&'a [String]>,
    /// The count of each item when paid at once, from the template's, 0 to leave it out
    /// (`adventures`: the Adventurine a stat raises, the auto-use items rolled apart); a claim left
    /// waiting pays its template's.
    pub(crate) adjust: Option<&'a Adjust<'a>>,
    /// Items given beside the claims' when paid at once, in the same give.
    pub(crate) extra: &'a [(String, u32)],
    /// Ad-hoc claims given beside them in the same commit, waiting with them or paid with them
    /// (the Chaos Factor's Credit Pouches).
    pub(crate) adhoc: &'a [AdHoc],
}

/// What [`WorldHost::give_claim`] gave, for its caller's frame.
pub(crate) struct Gave {
    /// The goods' own update.
    pub(crate) update: Option<RawMessage>,
    /// The 0x2E8 delta adding its claims to the window of its player in a world.
    pub(crate) added: Option<Delta>,
    /// What the Dragon Coin Boosts added to its goods, told after the frame's goods
    /// ([`WorldHost::deliver_doubled`]).
    pub(super) doubled: Option<Doubled>,
}

/// What claiming changed, for its one frame: the goods' own updates, the claims set and what the
/// Dragon Coin Boosts added.
#[derive(Default)]
struct Taken {
    goods: Vec<libretrv_codec::RawMessage>,
    rows: Vec<ClaimRow>,
    doubled: Vec<Doubled>,
    /// Whether a claim waits for a carry limit ([`ITEM_CAP_REACHED`]).
    capped: bool,
}

/// A claim a player's window lists: its key in 0x2E8 f0 (its `seq`), its class, whether it was
/// seen, whether it waits, and its element.
pub(super) struct Listed {
    pub(super) key: u64,
    class: &'static str,
    seen: bool,
    waiting: bool,
    pub(super) element: Val,
}

/// Trims `listed`, a window's claims, to the [`CLAIMS_KEPT`] the window lists (FACT 0x15e,
/// `FUN_1401910d0`) after an addition: the oldest receipt (a claim claimed or expired) goes first,
/// the oldest waiting claim only when every one waits, which the store keeps for the next entry to
/// list. Returns the keys removed, for the delta that removes them.
fn trim_window(listed: &mut Vec<Listed>) -> Vec<u64> {
    let mut removed = Vec::new();
    while listed.len() > CLAIMS_KEPT {
        let oldest = |waiting: bool| {
            let found = listed
                .iter()
                .enumerate()
                .filter(|(_, c)| c.waiting == waiting);
            found.min_by_key(|(_, claim)| claim.key).map(|(at, _)| at)
        };
        let Some(at) = oldest(false).or_else(|| oldest(true)) else {
            break;
        };
        removed.push(listed.remove(at).key);
    }
    removed
}

impl WorldHost {
    /// What `account`'s window lists at an entry whose login began at `started`: its waiting
    /// claims, oldest first, then those claimed since, newest first, at most [`CLAIMS_KEPT`].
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

    /// `session`'s window looked at its claims `looks` times in one burst (`ClientSeenAll`): the
    /// unseen claims it lists are marked seen, and the client is told in one
    /// frame.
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

/// `account`'s waiting claims that ended by `now` set Expired, kept in `taken`.
fn expire_claims(store: &mut Store, account: AccountId, now: i64, taken: &mut Taken) {
    let expired = store.claims().expire(account, now);
    let expired = expired.inspect_err(|error| warn!(%error, "claims did not expire"));
    let expired = expired.unwrap_or_default();
    if !expired.is_empty() {
        let rows = store.claims().list(account).unwrap_or_default();
        let rows = rows.into_iter().filter(|row| expired.contains(&row.seq));
        taken.rows.extend(rows);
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
            waiting: row.state == UNCLAIMED,
            element,
        })
    }

    /// A new waiting claim of the template `key` given at `now`, its expiry the template's; `None`
    /// without the template.
    pub(super) fn waiting(&self, key: &str, now: i64) -> Option<ClaimRow> {
        let template = self.registry.content().claims.get(key)?;
        let expires_at = match (template.expires_in, template.expiry) {
            (seconds, _) if seconds > 0 => Some(now + seconds * 1000),
            (0, kind @ (1 | 2)) => libretrv_world::crafting::next_reset(kind, now),
            _ => None,
        };
        Some(ClaimRow {
            template: Some(key.to_owned()),
            expires_at,
            ..new_row(now)
        })
    }

    /// A reward of play to `account`: the claims of `keys` as `claiming`
    /// gives them, paid at once or waiting, with `marks`; the caller tells [`Gave`].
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
            adjust: None,
            extra: &[],
            adhoc: &[],
        };
        self.give_claim_with(store, account, reward, marks)
    }

    /// [`WorldHost::give_claim`] of `reward`, a row's text kept in its `adhoc` as
    /// `{"text": [...]}`.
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
            adjust,
            extra,
            adhoc,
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
        for adhoc in adhoc {
            let mut row = ClaimRow {
                adhoc: serde_json::to_value(adhoc).ok(),
                ..new_row(now)
            };
            row.shown = self.listed(&row).is_some();
            rows.push(row);
        }
        if !waits {
            let mut paid = rows.clone();
            paid.iter_mut()
                .for_each(|row| (row.state, row.expires_at) = (CLAIMED, None));
            let writes: Vec<ClaimWrite<'_>> = paid.iter().map(ClaimWrite::Add).collect();
            let mut product = catalog.claimed(&content.claims, keys, claiming);
            if let Some(adjust) = adjust {
                let items = product.grants.iter_mut();
                let items = items.filter(|(kind, ..)| *kind == GRANT_ITEM);
                for (_, item, count) in items {
                    *count = adjust(item, *count);
                }
                product.grants.retain(|(_, _, count)| *count > 0);
            }
            let adhoc = adhoc.iter().flat_map(|adhoc| &adhoc.items);
            let extra =
                (extra.iter().chain(adhoc)).map(|(item, count)| (GRANT_ITEM, item.clone(), *count));
            product.grants.extend(extra);
            let given = if self.past_carry_limit(store, account, &product.grants) {
                Err(GiveError::NoRoom)
            } else {
                self.grant_inner(store, account, &product, Cost::Claim, marks, &writes)
            };
            match given {
                Ok(given) => {
                    let added = self.list_new(store, account, paid);
                    let (update, doubled) = (given.update, given.doubled);
                    return Ok(Gave {
                        update,
                        added,
                        doubled,
                    });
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
            doubled: None,
        })
    }

    /// Tells `account`'s player in a world `gave` in one frame: the goods' update, its claims,
    /// then what the Dragon Coin Boosts counted.
    pub(super) fn tell_gave(&mut self, account: AccountId, gave: Gave) {
        let session = self.session_of_account(account);
        let own = session.and_then(|session| Some(self.members.get(&session)?.entity.0));
        let added = gave.added.zip(own);
        let added = added.map(|(delta, own)| protocol::delta_update(own, &delta));
        let frame: Vec<RawMessage> = gave.update.into_iter().chain(added).collect();
        if let Some(session) = session {
            self.deliver_doubled(session, frame, gave.doubled.into_iter().collect());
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
        let shown = &mut self.members.get_mut(&session)?.claims;
        let removed = trim_window(shown);
        added.retain(|(key, _)| !removed.contains(key));
        let count = u64::try_from(shown.len()).unwrap_or_default();
        let delta = protocol::claims_delta((&added, &[], &removed), count);
        let delta = delta.inspect_err(|error| warn!(%error, "new claims could not be told"));
        delta.ok().filter(|_| !added.is_empty())
    }

    /// Pays `account`'s hidden waiting claims, oldest first, while they fit,
    /// each set Claimed in the commit that gives it; none is listed. Returns their goods' updates,
    /// what the Dragon Coin Boosts added to them, and whether one is left to retry: it did not
    /// fit, or was refused.
    pub(super) fn pay_hidden(
        &mut self,
        store: &mut Store,
        account: AccountId,
    ) -> (Vec<RawMessage>, Vec<Doubled>, bool) {
        let now = self.registry.wall_ms(Instant::now());
        let rows = store.claims().list(account);
        let rows = rows.inspect_err(|error| warn!(%error, "hidden claims did not read"));
        let hidden = rows.unwrap_or_default().into_iter();
        let hidden = hidden.filter(|row| row.state == UNCLAIMED && !row.shown);
        let (mut goods, mut doubled, mut left) = (Vec::new(), Vec::new(), false);
        for row in hidden.filter(|row| row.expires_at.is_none_or(|end| end > now)) {
            let grants = self.claim_product(&row).map(|product| product.grants);
            if self.past_carry_limit(store, account, grants.as_deref().unwrap_or_default()) {
                return (goods, doubled, true);
            }
            match self.pay_row(store, account, &row, Cost::Claim, now) {
                Ok((update, more)) => {
                    goods.extend(update);
                    doubled.extend(more);
                }
                Err(GiveError::NoRoom) => return (goods, doubled, true),
                Err(error) => {
                    warn!(?error, "a hidden claim not paid");
                    left = true;
                }
            }
        }
        (goods, doubled, left)
    }

    /// Pays `account`'s waiting claim `row` for `cost` as of `now`, set Claimed in the commit that
    /// gives its goods, or alone when it gives nothing; its goods' update and what the Dragon Coin
    /// Boosts added.
    fn pay_row(
        &mut self,
        store: &mut Store,
        account: AccountId,
        row: &ClaimRow,
        cost: Cost,
        now: i64,
    ) -> Result<(Option<RawMessage>, Option<Doubled>), GiveError> {
        let refused = GiveError::Refused(PurchaseRefusal::NotAllowed);
        let product = self.claim_product(row).ok_or(refused)?;
        // A name colour's (a board's prize, `contests`): given first, so that a claim set Claimed
        // has always paid it; for the template's seconds (ours), worn as a phone's mark is.
        let colour = (row.template.as_ref())
            .and_then(|key| self.registry.content().claims.get(key))
            .and_then(|claim| Some((claim.title_colour?, claim.expires_in)));
        if let Some((colour, seconds)) = colour {
            let hours = u32::try_from((seconds.saturating_add(3_599) / 3_600).max(1));
            let hours = hours.unwrap_or(u32::MAX);
            self.mark_name(store, account, colour, hours);
        }
        let write = [ClaimWrite::Set {
            id: &row.id,
            state: CLAIMED,
            at: now,
        }];
        match self.grant_inner(store, account, &product, cost, &[], &write) {
            Ok(given) => Ok((given.update, given.doubled)),
            Err(GiveError::Refused(PurchaseRefusal::AlreadyOwn)) => {
                let set = store.claims().set_state(account, &row.id, CLAIMED, now);
                set.inspect_err(|error| warn!(%error, "a claim not set claimed"))
                    .map_err(|_| refused)?;
                Ok((None, None))
            }
            Err(error) => Err(error),
        }
    }

    /// An admin's gift to `account`: a claim that waits, listed at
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
        let mut row = self.gift_claim(&gift, now)?;
        row.seq = store.claims().add(account, &row)?;
        let note = match gift {
            Gift::Template(key) => key,
            Gift::AdHoc(_) => "ad-hoc".to_owned(),
        };
        super::progress::audit_progress(store, actor, "claims.grant", account, &note);
        Ok(self.tell_new_claim(account, &row))
    }

    /// The waiting claim `gift` gives at `now`, its id new and its seq left for the store.
    ///
    /// # Errors
    ///
    /// [`GiftRefusal::NoTemplate`], [`GiftRefusal::NoItem`], or one of [`Self::gift_listed`]'s.
    pub(crate) fn gift_claim(&self, gift: &Gift, now: i64) -> Result<ClaimRow, GiftRefusal> {
        let row = match gift {
            Gift::Template(key) => self.waiting(key, now).ok_or(GiftRefusal::NoTemplate)?,
            Gift::AdHoc(adhoc) => {
                let items = &self.registry.content().items;
                if adhoc
                    .items
                    .iter()
                    .any(|(item, _)| items.get(item).is_none())
                {
                    return Err(GiftRefusal::NoItem);
                }
                ClaimRow {
                    adhoc: serde_json::to_value(adhoc).ok(),
                    ..new_row(now)
                }
            }
        };
        self.gift_listed(&row)?;
        Ok(row)
    }

    /// `account`'s player's `/redeem` at `at` of the code that reads as the digest `code`
    /// (`crate::identity::codes::redeem_digest`; `None` for text that is none): a live redeem
    /// code it has not redeemed puts the code's claim in its Claims window, with the client's
    /// toast, as an admin's gift does; one use spent, the redemption kept and the claim stored in
    /// one transaction. A player tries one code in data/rewards.yaml's `codes.redeem_every_ms`
    /// (ours), so that guessing is slow.
    ///
    /// # Errors
    ///
    /// The refusal; nothing is stored then.
    pub(crate) fn redeem_code(
        &mut self,
        store: &mut Store,
        account: AccountId,
        code: Option<[u8; 32]>,
        at: Instant,
    ) -> Result<(), RedeemRefusal> {
        let every = Duration::from_millis(RewardsData::builtin().codes.redeem_every_ms);
        let session = self.session_of_account(account);
        let member = session.and_then(|session| self.members.get_mut(&session));
        let member = member.ok_or(RedeemRefusal::NotNow)?;
        if member.redeemed.is_some_and(|last| at < last + every) {
            return Err(RedeemRefusal::TooSoon);
        }
        member.redeemed = Some(at);
        let code = code.ok_or(RedeemRefusal::Unknown)?;
        let refused = |error: StoreError| match error {
            StoreError::Auth(AuthRefusal::Redeemed) => RedeemRefusal::Redeemed,
            StoreError::Auth(_) => RedeemRefusal::Unknown,
            error => {
                warn!(%error, "a redeem code did not read or store");
                RedeemRefusal::NotNow
            }
        };
        let now = time::OffsetDateTime::now_utc();
        let found = store
            .auth()
            .redeemable(account, &code, now)
            .map_err(refused)?;
        let gift = found.claim.as_deref().map(serde_json::from_str::<Gift>);
        let Some(Ok(gift)) = gift else {
            warn!(code = found.id, "a redeem code's claim does not read");
            return Err(RedeemRefusal::NotServed);
        };
        let wall = self.registry.wall_ms(at);
        let mut row = self.gift_claim(&gift, wall).map_err(|refusal| {
            debug!(code = found.id, %refusal, "a redeem code's claim is not given");
            RedeemRefusal::NotServed
        })?;
        let redeemed = store
            .auth()
            .redeem(Actor::server(), account, &code, &row, now);
        row.seq = redeemed.map_err(refused)?;
        self.tell_new_claim(account, &row);
        Ok(())
    }

    /// `row` as a gift's claim lists it: refused when it does not fit its class or would wait
    /// hidden behind a level.
    fn gift_listed(&self, row: &ClaimRow) -> Result<Listed, GiftRefusal> {
        let listed = self.listed(row).ok_or(GiftRefusal::Guarded)?;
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
        Ok(listed)
    }

    /// The claim of an admin's gift of `adhoc` to every account (`claims.grant_all`), expiring at
    /// `expires` (Unix ms), its id and seq left for each account's own.
    ///
    /// # Errors
    ///
    /// [`GiftRefusal::NoItem`], or one of [`Self::gift_listed`]'s.
    pub(crate) fn gift_row(&self, adhoc: &AdHoc, expires: i64) -> Result<ClaimRow, GiftRefusal> {
        let now = self.registry.wall_ms(Instant::now());
        let items = &self.registry.content().items;
        if adhoc
            .items
            .iter()
            .any(|(item, _)| items.get(item).is_none())
        {
            return Err(GiftRefusal::NoItem);
        }
        let row = ClaimRow {
            adhoc: serde_json::to_value(adhoc).ok(),
            expires_at: Some(expires),
            ..new_row(now)
        };
        self.gift_listed(&row)?;
        Ok(row)
    }

    /// Lists `row`, stored, in the claims window of `account`'s player with the client's toast,
    /// when that player is in a world of this host; whether it was.
    pub(crate) fn tell_new_claim(&mut self, account: AccountId, row: &ClaimRow) -> bool {
        let Some(listed) = self.listed(row) else {
            return false;
        };
        let session = self.session_of_account(account);
        let session = session.filter(|session| self.registry.world_of(*session).is_some());
        let Some((session, member)) =
            session.and_then(|session| Some((session, self.members.get_mut(&session)?)))
        else {
            return false;
        };
        let listed = Listed {
            key: u64::try_from(row.seq).unwrap_or_default(),
            ..listed
        };
        let added = [(listed.key, listed.element.clone())];
        member.claims.push(listed);
        let removed = trim_window(&mut member.claims);
        let count = u64::try_from(member.claims.len()).unwrap_or_default();
        let told = (&added[..], &[][..], &removed[..]);
        match protocol::claims_update(member.entity.0, told, count) {
            Ok(update) => self.deliver_frame(session, vec![update], Delivery::Reliable),
            Err(error) => warn!(%error, "a gift's claim could not be told"),
        }
        true
    }

    /// `session`'s player's CLAIM of its claim `id` at `at`, answered in one frame:
    /// a waiting claim its window lists is paid, a repeat succeeds again, and any other gets
    /// `ClaimFailed`. A press within `claims.claim_every_ms` of its last gets `ClaimFailed (id, 0)`
    /// and touches no row: the client keeps that much between presses itself (FACT), so only a
    /// modified one presses faster.
    pub(crate) fn claim(&mut self, store: &mut Store, session: SessionId, id: &str, at: Instant) {
        let every = Duration::from_millis(RewardsData::builtin().claims.claim_every_ms);
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        let (account, own, last) = (member.account, member.entity.0, member.claimed);
        member.claimed = Some(at);
        if last.is_some_and(|last| at < last + every) {
            debug!(session = %session, "a CLAIM pressed too soon; refused");
            let failed = protocol::claim_answer(own, id, Some(0));
            self.deliver_frame(session, vec![failed], Delivery::Reliable);
            return;
        }
        let now = self.registry.wall_ms(at);
        let mut taken = Taken::default();
        expire_claims(store, account, now, &mut taken);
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

    /// `session`'s player's CLAIM ALL: its window's waiting claims, oldest
    /// first, each paid as [`WorldHost::claim`] pays it, up to the data's limit at a press.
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
        expire_claims(store, account, now, &mut taken);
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

    /// Pays `session`'s waiting claim `row` as of `now`, kept in `taken`;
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
        let grants = self.claim_product(&row).map(|product| product.grants);
        if self.past_carry_limit(store, account, grants.as_deref().unwrap_or_default()) {
            taken.capped = true;
            return Err(CAP_REACHED);
        }
        match self.pay_row(store, account, &row, Cost::Claimed(session), now) {
            Ok((update, doubled)) => {
                taken.goods.extend(update);
                taken.doubled.extend(doubled);
            }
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

    /// Whether `grants`' items would put `account`'s player past a carry limit, each item's
    /// counts together (`Registry::carry_room`: its stacks, listings and expansion counted; a
    /// player in no world and staff pass).
    fn past_carry_limit(
        &self,
        store: &mut Store,
        account: AccountId,
        grants: &[(i64, String, u32)],
    ) -> bool {
        let Some(session) = self.session_of_account(account) else {
            return false;
        };
        let mut adding = BTreeMap::<&str, u64>::new();
        for (_, item, count) in grants.iter().filter(|(kind, ..)| *kind == GRANT_ITEM) {
            *adding.entry(item.as_str()).or_default() += u64::from(*count);
        }
        adding.into_iter().any(|(item, count)| {
            let room = self.registry.carry_room(store, session, item);
            let room =
                room.inspect_err(|error| warn!(%error, "a claim's carry limit did not read"));
            room.ok().flatten().is_some_and(|room| room < count)
        })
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
    /// change of the claims `taken` set (f2, and f9 and f11 of a Claimed one), `answer`, then what
    /// the Dragon Coin Boosts counted.
    fn tell_taken(
        &mut self,
        session: SessionId,
        taken: Taken,
        answer: Option<libretrv_codec::RawMessage>,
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
            (shown.element, shown.waiting) = (listed.element, listed.waiting);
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
            return self.end_doubled(session, taken.doubled);
        };
        let count = u64::try_from(member.claims.len()).unwrap_or_default();
        let mut frame = taken.goods;
        if !changes.is_empty() {
            match protocol::claims_update(member.entity.0, (&[], &changes, &[]), count) {
                Ok(update) => frame.push(update),
                Err(error) => warn!(%error, "a claim's change could not be told"),
            }
        }
        if taken.capped {
            frame.push(protocol::keyed_world_line(ITEM_CAP_REACHED, &[]));
        }
        frame.extend(answer);
        self.deliver_doubled(session, frame, taken.doubled);
    }
}

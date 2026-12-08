//! The operations methods' parameters and results: `server.reload`, the account snapshots,
//! restore, export and deletion, the economy flow, the trade history, the gift to every
//! account and the redeem codes.

use serde::{Deserialize, Serialize};

use crate::results::AccountLabel;
use crate::types::{AccountId, AccountRef, InvalidValue, PrefabPath, Timestamp};

/// The most rows `economy.flow` and `trade.history` list.
pub const FLOW_LIMIT_MAX: u32 = 1_000;
/// The rows `economy.flow` and `trade.history` list without a limit.
pub const FLOW_LIMIT_DEFAULT: u32 = 50;
/// The most stacks one `claims.grant_all` gift holds.
pub const GIFT_ITEMS_MAX: usize = 10;
/// The longest a `claims.grant_all` gift waits, in days.
pub const GIFT_DAYS_MAX: u32 = 365;
/// How long a `claims.grant_all` gift waits without `days` (ours).
pub const GIFT_DAYS_DEFAULT: u32 = 14;
/// Shortest and longest code an admin chooses for `redeem.create`, in letters and digits (ours).
pub const REDEEM_CODE_CHARS: std::ops::RangeInclusive<usize> = 4..=24;

/// Parameters of `account.restore`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestoreParams {
    /// The account.
    pub account: AccountRef,
    /// The snapshot put back (`account.snapshots` lists them).
    pub snapshot: i64,
    /// Must be `true`.
    pub confirm: bool,
}

/// Parameters of `account.delete`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeleteParams {
    /// The account.
    pub account: AccountRef,
    /// Must be `true`.
    pub confirm: bool,
}

/// Parameters of `economy.flow`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlowParams {
    /// The account.
    pub account: AccountRef,
    /// Only this item's moves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<PrefabPath>,
    /// How many of each ledger's newest rows, 1 to [`FLOW_LIMIT_MAX`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// Parameters of `trade.history`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TradeHistoryParams {
    /// Only the trades this account was in; every account's without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<AccountRef>,
    /// How many of the newest, 1 to [`FLOW_LIMIT_MAX`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// One stack of a gift or a trade.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stack {
    /// The item's prefab.
    pub item: PrefabPath,
    /// How many, at least 1.
    pub count: u32,
}

/// Parameters of `claims.grant_all`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GrantAllParams {
    /// The gift's stacks, 1 to [`GIFT_ITEMS_MAX`].
    pub items: Vec<Stack>,
    /// The `$AdHocClaim_` text's end (`GiftFromOperationsTeam` without it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The days it waits before it expires, 1 to [`GIFT_DAYS_MAX`] ([`GIFT_DAYS_DEFAULT`] without
    /// it): every account that logs in before then gets it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<u32>,
}

/// Parameters of `redeem.create`: a code each of `uses` accounts may redeem once, for a claim of
/// a template or of items. Its `Debug` leaves out the code.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RedeemCreateParams {
    /// The claim template's key (`tome_flux`), when no items.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    /// The claim's stacks, 1 to [`GIFT_ITEMS_MAX`], when no template.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<Stack>,
    /// The `$AdHocClaim_` text's end of an item claim (`SpecialCampaignItem` without it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The accounts that may redeem it, each once: 1 to [`crate::INVITE_USES_MAX`].
    pub uses: u32,
    /// Days it lives, 1 to [`crate::CODE_DAYS_MAX`]; never ends when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<u32>,
    /// The code itself, [`REDEEM_CODE_CHARS`] letters and digits (dashes, spaces and case aside);
    /// trvd makes one when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// Who or what it is for, at most [`crate::INVITE_NOTE_MAX`] characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl std::fmt::Debug for RedeemCreateParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RedeemCreateParams")
            .field("template", &self.template)
            .field("items", &self.items)
            .field("uses", &self.uses)
            .field("days", &self.days)
            .field("code", &self.code.as_ref().map(|_| "<secret>"))
            .finish_non_exhaustive()
    }
}

impl RedeemCreateParams {
    pub(crate) fn check(&self) -> Result<(), InvalidValue> {
        match (&self.template, self.items.is_empty()) {
            (Some(_), false) | (None, true) => {
                return Err(InvalidValue::new("a redeem code gives a template or items"));
            }
            (Some(_), true) if self.text.is_some() => {
                return Err(InvalidValue::new("a template's claim keeps its own text"));
            }
            (None, false) => GrantAllParams {
                items: self.items.clone(),
                text: None,
                days: None,
            }
            .check()?,
            (Some(_), true) => {}
        }
        if !(1..=crate::INVITE_USES_MAX).contains(&self.uses) {
            return Err(InvalidValue::new(format!(
                "uses must be 1 to {}",
                crate::INVITE_USES_MAX
            )));
        }
        if self
            .days
            .is_some_and(|days| !(1..=crate::CODE_DAYS_MAX).contains(&days))
        {
            return Err(InvalidValue::new(format!(
                "days must be 1 to {}",
                crate::CODE_DAYS_MAX
            )));
        }
        let read = self.code.as_deref().map(redeem_code_text);
        if read.as_ref().is_some_and(Option::is_none) {
            return Err(InvalidValue::new(format!(
                "a code is {} to {} letters and digits",
                REDEEM_CODE_CHARS.start(),
                REDEEM_CODE_CHARS.end()
            )));
        }
        match &self.note {
            Some(note) if note.chars().count() > crate::INVITE_NOTE_MAX => Err(InvalidValue::new(
                format!("a note is at most {} characters", crate::INVITE_NOTE_MAX),
            )),
            Some(note) => crate::types::check_free_text("note", note),
            None => Ok(()),
        }
    }
}

/// A redeem code as it is stored and typed: its letters and digits, upper case, without dashes,
/// spaces or underscores; `None` when that is not [`REDEEM_CODE_CHARS`] ASCII letters and digits.
#[must_use]
pub fn redeem_code_text(typed: &str) -> Option<String> {
    let text: String = typed
        .chars()
        .filter(|c| !matches!(c, '-' | ' ' | '_'))
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let fits =
        REDEEM_CODE_CHARS.contains(&text.len()) && text.bytes().all(|b| b.is_ascii_alphanumeric());
    fits.then_some(text)
}

impl FlowParams {
    pub(crate) fn check(&self) -> Result<(), InvalidValue> {
        check_limit(self.limit)
    }
}

impl TradeHistoryParams {
    pub(crate) fn check(&self) -> Result<(), InvalidValue> {
        check_limit(self.limit)
    }
}

impl GrantAllParams {
    pub(crate) fn check(&self) -> Result<(), InvalidValue> {
        if self.items.is_empty() || self.items.len() > GIFT_ITEMS_MAX {
            return Err(InvalidValue::new(format!(
                "a gift holds 1 to {GIFT_ITEMS_MAX} stacks"
            )));
        }
        if let Some(stack) = self
            .items
            .iter()
            .find(|s| !(1..=crate::GRANT_MAX).contains(&s.count))
        {
            return Err(InvalidValue::new(format!(
                "{}: count must be between 1 and {}",
                stack.item.as_str(),
                crate::GRANT_MAX
            )));
        }
        if self
            .days
            .is_some_and(|days| !(1..=GIFT_DAYS_MAX).contains(&days))
        {
            return Err(InvalidValue::new(format!(
                "days must be between 1 and {GIFT_DAYS_MAX}"
            )));
        }
        Ok(())
    }
}

fn check_limit(limit: Option<u32>) -> Result<(), InvalidValue> {
    if limit.is_some_and(|n| !(1..=FLOW_LIMIT_MAX).contains(&n)) {
        return Err(InvalidValue::new(format!(
            "limit must be between 1 and {FLOW_LIMIT_MAX}"
        )));
    }
    Ok(())
}

/// Result of `server.reload`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReloadReport {
    /// trvd.yaml's keys that changed and took effect.
    pub applied: Vec<String>,
    /// trvd.yaml's keys that changed and take a restart.
    pub restart: Vec<String>,
    /// The data files of `world.data_dir` that changed and took effect, for the worlds made from
    /// now on.
    pub data_files: Vec<String>,
    /// The client build trvd lets in.
    pub build: Option<String>,
    /// Whether this reload found a patched client build and let it in.
    pub build_changed: bool,
    /// What the reload found and left as it was, each in a line.
    pub notes: Vec<String>,
    /// The worlds running, which keep their data until they end.
    pub worlds_kept: u64,
}

/// One snapshot of `account.snapshots`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotInfo {
    /// Its id.
    pub id: i64,
    /// When it was taken.
    pub taken_at: Timestamp,
    /// Why.
    pub reason: String,
    /// Its size in bytes.
    pub bytes: u64,
}

/// Result of `account.restore`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreResult {
    /// The account.
    pub account: AccountLabel,
    /// The snapshot put back.
    pub snapshot: i64,
    /// The snapshot of the profile it replaced: restoring it undoes this.
    pub replaced: i64,
}

/// Result of `account.delete`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteResult {
    /// The account's id, which stays nameless.
    pub account: AccountId,
    /// Rows deleted.
    pub deleted: u64,
    /// Rows whose column naming it was emptied.
    pub emptied: u64,
    /// Rows kept under its id: the ledgers and the clubs' records.
    pub kept: u64,
}

/// One item move of `economy.flow`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemFlowRow {
    /// When.
    pub at: Timestamp,
    /// The item.
    pub prefab: String,
    /// How many came (above 0) or went.
    pub delta: i64,
    /// What wrote it: `world`, `trade`, `market`, `store`, `claim` or `restore`.
    pub source: String,
}

/// One currency move of `economy.flow`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WalletFlowRow {
    /// When.
    pub at: Timestamp,
    /// `credits` or `cubits`.
    pub currency: String,
    /// How much came or went.
    pub delta: i64,
    /// Why.
    pub reason: String,
    /// The store product, if one moved it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product: Option<String>,
}

/// Result of `economy.flow`: the newest moves first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EconomyFlow {
    /// The account.
    pub account: AccountLabel,
    /// Its item moves.
    pub items: Vec<ItemFlowRow>,
    /// Its currency moves.
    pub wallet: Vec<WalletFlowRow>,
}

/// One stack of a finished trade.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TradedStack {
    /// The item.
    pub prefab: String,
    /// How many.
    pub count: u32,
}

/// One finished trade of `trade.history`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TradeHistoryRow {
    /// Its `trade_log` row.
    pub id: i64,
    /// When.
    pub at: Timestamp,
    /// The two accounts, the initiator first.
    pub between: [AccountLabel; 2],
    /// What each gave, in `between`'s order.
    pub gave: [Vec<TradedStack>; 2],
}

/// Result of `claims.grant_all`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrantedAll {
    /// The accounts given it: every allowed one.
    pub accounts: u64,
    /// Those whose player was in a world, and was told at once.
    pub online: u64,
    /// When it expires.
    pub expires: Timestamp,
}
